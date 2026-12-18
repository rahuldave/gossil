//! Validate exact private history and native projections after admission of the immutable root.
//!
//! This validator grants no schema, owner, checkout-root or provider authority.
//! Its caller must authenticate those sealed facts and the unchanged public S.
//!
//! ## Recommendations
//! Admit this family only together with the immutable catalog 25 boundary.
use super::history_proof::{Replay, SharedTables};
use super::issue_ticket::assign_tags;
use super::recording_manifest::{
    ManifestFile, ManifestParent, PrivateManifestSpec, PrivateParents, build_private_manifest,
};
use super::update::{because, columns, ensure, text_value};
use super::{AdmissionLimits, ParseWork, StorageError};
use crate::storage::{WriteTransaction, content::Budget, policy::Principal};
use libsql::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Describe an authenticated file in a complete tree, without retaining staged payload bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RecordedFile {
    /// Exact canonical relative path.
    pub(super) path: String,
    /// Verified native name.
    pub(super) hash: String,
    /// Actual existing native identity, stored full or as a Fossil delta.
    pub(super) rid: i64,
    /// Native regular/executable mode.
    pub(super) mode: i64,
}
/// Retain one verified full manifest in first-parent order.
#[derive(Clone)]
pub(super) struct RecordedCommit {
    /// Actual native identity.
    pub(super) rid: i64,
    /// Verified native name.
    pub(super) hash: String,
    /// Original validated native date token.
    pub(super) date: Vec<u8>,
    /// Native Julian day from the selected SQL provider.
    pub(super) julian: f64,
    /// Manifest's unchanged operation receipt.
    pub(super) receipt: i64,
    /// Complete immutable file tree.
    pub(super) files: Vec<RecordedFile>,
    /// The parents of the P card, in order. The shared root has none. A check-in of
    /// Gossil names exactly one: the check-in before it on its branch, or the check-in
    /// that a new branch starts from. A merge of stock Fossil names a second.
    pub(super) parents: Vec<String>,
}

/// The refusal of a branch that starts from a check-in C of a compartment, or of a first
/// C that does not follow the shared root.
const COMPARTMENT_START: &str = "recording compartment branch start: no branch other than a branch of a compartment starts from a check-in C of a compartment";

/// Say whether a branch is a compartment branch of a code branch, whose open leaves may
/// be several (CBR-07).
/// # Arguments
/// * `name` - The branch.
/// # Returns
/// True for `gossil-compartment/ID/NAME`.
fn fork_of_notes(name: &str) -> bool {
    super::compartment_branch::compartment_id(name)
        .is_some_and(|id| name.len() > super::compartment_branch::PREFIX.len() + id.len())
}

/// The refusal of a branch `gossil-compartment/ID` whose ID names no private compartment.
const COMPARTMENT_NAME: &str = "recording compartment branch name: the branch gossil-compartment/ID or gossil-compartment/ID/NAME names no private compartment";

/// Retain the authenticated history that the full proof read.
pub(super) struct RecordedHistory {
    /// Authenticated empty public root, independently admitted by the caller.
    pub(super) shared: RecordedCommit,
    /// The tips that the proof kept, oldest first: the tip of `trunk`, when it has a
    /// check-in, then the leaf of each other branch.
    pub(super) commits: Vec<RecordedCommit>,
    /// The count of check-ins that the proof read.
    pub(super) checkins: usize,
}

/// Name how much of the history [`WriteTransaction::walk_recorded_history`] reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reach {
    /// Every check-in and the row of each of its files, for the full
    /// proof. The walk reads no file content, because the proof reads every stored
    /// artifact once before it.
    Proof,
    /// At most the second number of check-ins, newest first across the branches, for a
    /// page of the timeline. The walk keeps no fact of the first number of them, which
    /// the page skips, apart from the hash, which it uses to find a loop. It reads no
    /// file content, and each check-in has an empty file list.
    Manifests(usize, usize),
    /// The tip of each branch and the parents of each tip, for a commit or an update. The
    /// walk reads the row of each of their files, and not its content.
    Parent,
}

/// The T cards of a new branch that a private manifest holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct BranchCards {
    /// The value of `T *branch * NAME`.
    pub(super) name: String,
    /// The name of the card `T -sym-OLD *`, when the manifest has one.
    pub(super) cancel: Option<String>,
    /// The name of each card `T -sym-NAME *`, in the order of the manifest. Gossil
    /// writes one. Stock `fossil branch new` writes one for each propagating tag of
    /// its basis.
    pub(super) cancels: Vec<String>,
}

/// The kind of a chain of commits that a walk reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LineKind {
    /// The chain of commits of `trunk`.
    Shared,
    /// The check-ins of one private branch from its leaf back to its first check-in.
    Branch,
    /// The check-ins of one shared branch other than `trunk`, from its leaf back to its
    /// first check-in.
    SharedBranch,
}

/// The leaf of a private branch, or of a shared branch other than `trunk`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct BranchTip {
    /// The RID of the leaf.
    pub(super) rid: i64,
    /// The full hash of the leaf.
    pub(super) hash: String,
    /// The name of the branch.
    pub(super) name: String,
    /// True when the leaf has the tag `closed`.
    pub(super) closed: bool,
    /// True for the leaf of a private branch, false for one of a shared branch.
    pub(super) private: bool,
}

/// The first row of `leaf` other than the shared root `?1` with a child on its branch,
/// which Fossil's `leaf_eval` never leaves. Each child link counts, a merge too, as in Fossil.
const STALE_LEAF: &str = "SELECT CAST(b.uuid AS BLOB) FROM leaf l JOIN blob b ON b.rid=l.rid WHERE l.rid<>?1 AND EXISTS(SELECT 1 FROM plink p WHERE p.pid=l.rid AND coalesce((SELECT x.value FROM tagxref x WHERE x.tagid=8 AND x.tagtype>0 AND x.rid=p.cid),'trunk')=coalesce((SELECT x.value FROM tagxref x WHERE x.tagid=8 AND x.tagtype>0 AND x.rid=l.rid),'trunk')) ORDER BY l.rid LIMIT 1";

/// The tips that [`WriteTransaction::line_tips`] finds.
#[derive(Clone, Debug, Default)]
pub(super) struct Tips {
    /// The tip of `trunk`, or `None` before its first check-in.
    pub(super) shared: Option<String>,
    /// The leaf of each private branch and of each shared branch other than `trunk`, in
    /// RID order.
    pub(super) branches: Vec<BranchTip>,
    /// True when the repository has a check-in of a branch other than `trunk`.
    pub(super) any_branch: bool,
    /// Each other open leaf of `trunk` beside the tip, a fork, as Fossil counts one.
    pub(super) forks: Vec<String>,
}

/// One line of a walk: its kind, its next check-in, and what waits on it.
pub(super) struct WalkLine {
    /// The kind of the line.
    kind: LineKind,
    /// The hash of the next check-in to read, or `None` at the end of the line.
    cursor: Option<String>,
    /// The check-in read and not yet given, with the length of its manifest.
    head: Option<(WalkedCommit, Option<usize>)>,
    /// A check-in of the proof that waits for its first parent.
    waiting: Option<(WalkedCommit, Option<usize>)>,
    /// True until the walk gives the tip of the line.
    first: bool,
    /// The name of a private or shared branch.
    name: Option<String>,
    /// For a branch, the RID and date of its first check-in, from the row of its leaf.
    origin: Option<(i64, f64)>,
    /// For a side line of stock Fossil, the check-in where it joins another line, which
    /// ends it.
    stop: Option<String>,
}

impl WalkLine {
    /// Start a line at its tip.
    /// # Arguments
    /// * `kind` - The kind of the line.
    /// * `tip` - The tip, or `None` for a line with no check-in.
    /// * `name` - The name of a private branch.
    /// # Returns
    /// The line.
    fn new(kind: LineKind, tip: Option<String>, name: Option<String>) -> Self {
        Self {
            kind,
            cursor: tip,
            head: None,
            waiting: None,
            first: true,
            name,
            origin: None,
            stop: None,
        }
    }
}

/// What [`WriteTransaction::branch_facts`] gives for one W.
struct BranchFacts {
    /// The branch that the first W of a branch cancels.
    cancel: Option<String>,
    /// The other tags that the first S of a shared branch from stock Fossil cancels.
    extra: Vec<String>,
}

/// Hold the facts of one check-in that a walk kept, after it dropped the manifest.
pub(super) struct WalkedCommit {
    /// The identity, date, receipt, files and parents of the check-in.
    pub(super) commit: RecordedCommit,
    /// True for a private check-in, a W of a private branch.
    pub(super) private: bool,
    /// True for a check-in of a branch other than `trunk`: a W of a private branch, or
    /// an S of a shared branch.
    pub(super) branch: bool,
    /// The T cards of a new branch, for a check-in that starts its branch.
    pub(super) start: Option<BranchCards>,
    /// True when a check-in of a branch has the card `T +closed *` of `commit --close`.
    pub(super) close: bool,
    /// The name of each card `T +sym-NAME *` of `commit --tag`, in the order of the
    /// manifest.
    pub(super) tags: Vec<String>,
    /// Each code card `T +gossil-code * HASH` or `T +gossil-git * OID` of the manifest,
    /// in its order. A check-in C holds exactly one (rule P1 of the compartment branches
    /// amendment), and every other check-in none.
    pub(super) code: Vec<(super::recording_manifest::CardKind, String)>,
    /// The U card of the manifest, when it has one.
    pub(super) user: Option<Vec<u8>>,
    /// The C card of the manifest, when it has one.
    pub(super) comment: Option<Vec<u8>>,
    /// The receipt of each file, in the order of the files, when the walk checked them.
    pub(super) receipts: Vec<i64>,
    /// True for a check-in that the walk checks by the rules of Fossil, through
    /// [`check_foreign_manifest`] and the rows of its crosslink, and not as the manifest
    /// that Gossil would rebuild byte for byte. It is each public check-in, whoever wrote
    /// it: `gos v commit`, a push, a pull or `fossil commit` in the SQLite file. A read
    /// also takes a private check-in that the private ledger lacks, one of stock Fossil,
    /// so that the read goes on. `gos v verify` refuses it.
    pub(super) fossil_rules: bool,
    /// The new and the prior name of each file that a check-in of stock Fossil renamed.
    pub(super) renames: Vec<(String, String)>,
    /// The target of each Q card of a check-in of stock Fossil, and true for a `-`
    /// card, which backs the target out.
    pub(super) cherrypicks: Vec<(String, bool)>,
}

/// Hold what one walk of the branches read.
///
/// The walk keeps the facts of each check-in, and not its manifest or the parse of
/// the manifest. So its memory follows the facts that it keeps and the largest
/// manifest, and not the size of every manifest of the history.
pub(super) struct Walk {
    /// The shared root.
    pub(super) shared: RecordedCommit,
    /// The U and C cards of the shared root, when it has them.
    pub(super) shared_cards: (Option<Vec<u8>>, Option<Vec<u8>>),
    /// The hash of the head of the working copy, or `None` when it is at the shared
    /// root. The walk starts at the tips, which can be later versions.
    pub(super) current: Option<String>,
    /// The generation of the checkout. Each update adds 1, and each commit adds the
    /// count of check-ins that it writes, so it is at least the count of check-ins.
    pub(super) generation: i64,
    /// The pending version of the checkout.
    pub(super) pending: i64,
    /// The most check-ins that the history can hold: the sum of the generations of
    /// every checkout, and of the closed ones.
    pub(super) bound: i64,
    /// The head of each working copy that the walk checks against the branches, as
    /// `current` gives it: the selected checkout, or each checkout for the proof.
    pub(super) currents: Vec<Option<String>>,
    /// The leaf of each private branch and of each shared branch other than `trunk`,
    /// newest first.
    pub(super) branch_tips: Vec<BranchTip>,
    /// The other open public leaves of each branch, the forks.
    pub(super) forks: Vec<String>,
    /// The facts of each check-in kept, oldest first. A page keeps each check-in after
    /// its offset. A commit and the full proof keep the tip of each line, and the proof
    /// keeps them without their cards.
    pub(super) commits: Vec<WalkedCommit>,
    /// The count of check-ins that the walk read.
    pub(super) read: usize,
    /// The replay of each check-in, which only the full proof makes.
    pub(super) replay: Option<Replay>,
    /// The count of newest check-ins that the walk read and did not keep.
    pub(super) skipped: usize,
    /// True when the walk reached the shared root on each branch, so it read every
    /// check-in.
    pub(super) complete: bool,
    /// The lines that the walk reads.
    pub(super) lines: Lines,
}

/// The lines that a walk reads: all of them, or the part that a read command covers
/// (D1 of the compartment addressing amendment).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Lines {
    /// Every line, for the proof, a commit, an update and a whole timeline.
    All,
    /// Every line but the branch of each compartment, which is the code.
    Code,
    /// Only the branch of this name, the branch of one compartment, with no side line.
    Branch(String),
}

impl Walk {
    /// Keep the check-ins of the walk as a history.
    #[cfg(test)]
    /// # Returns
    /// The shared root and the check-ins kept, oldest first.
    pub(super) fn history(self) -> RecordedHistory {
        RecordedHistory {
            shared: self.shared,
            commits: self
                .commits
                .into_iter()
                .map(|walked| walked.commit)
                .collect(),
            checkins: self.read,
        }
    }

    /// Give the tip of `trunk` that a commit or the full proof kept.
    /// # Returns
    /// The newest kept check-in of `trunk`, or `None` when it has none.
    pub(super) fn trunk_tip(&self) -> Option<&RecordedCommit> {
        self.commits
            .iter()
            .rev()
            .find(|walked| !walked.private && !walked.branch)
            .map(|walked| &walked.commit)
    }

    /// Give the tip of `trunk`, or the shared root when it has no check-in.
    /// # Returns
    /// The newest kept check-in of `trunk`, or the root.
    pub(super) fn trunk(&self) -> &RecordedCommit {
        self.trunk_tip().unwrap_or(&self.shared)
    }
}

/// The refusal of a history whose count of check-ins does not fit the generation of
/// the checkout.
const MISMATCH: &str = "recording generation/history mismatch";

/// The refusal of check-ins whose parents do not form the branches.
const EXACT_PARENTS: &str = "recording exact parents";

/// Describe a newly inserted manifest and its complete captured file tree.
pub(super) struct ProjectionInput<'a> {
    /// Native identity of the newly inserted manifest.
    pub(super) rid: i64,
    /// The parse of the canonical full manifest, which the projection takes.
    pub(super) artifact: crate::artifact::ParsedArtifact,
    /// Complete captured tree with actual native content identities.
    pub(super) files: &'a [RecordedFile],
}

/// Name the parents of a new or recorded check-in, which give its native rows.
#[derive(Clone, Copy)]
pub(super) struct Parents<'a> {
    /// The shared root.
    pub(super) root: &'a RecordedCommit,
    /// The first parent: the check-in before it on its branch, or the check-in that a
    /// new branch starts from.
    pub(super) primary: &'a RecordedCommit,
    /// The merged check-in of a merge of stock Fossil, its second parent. A check-in of
    /// Gossil has none.
    pub(super) included: Option<&'a RecordedCommit>,
    /// True for a private check-in, a W.
    pub(super) private: bool,
    /// For a check-in of a branch other than `trunk`, the name of its branch and, for
    /// the first check-in of the branch, its T cards of a new branch.
    pub(super) branch: Option<BranchParent<'a>>,
}

/// What a check-in W of a private branch adds to its parents.
#[derive(Clone, Copy)]
pub(super) struct BranchParent<'a> {
    /// The name of the branch.
    pub(super) name: &'a str,
    /// The branch name that its card `T -sym-OLD *` cancels, for the first W of the
    /// branch, or `None` for a later W or a first W that cancels nothing.
    pub(super) cancel: Option<&'a str>,
    /// True for the first W of the branch, which has the T cards of a new branch.
    pub(super) start: bool,
    /// The RID and the date of the first W of the branch, which the inherited tag rows
    /// of a later W name.
    pub(super) origin: (i64, f64),
    /// True for a check-in with the card `T +closed *` of `commit --close`.
    pub(super) close: bool,
    /// The other tags that the first check-in of a branch cancels, for one that stock
    /// `fossil branch new` wrote from a basis with propagating tags.
    pub(super) extra: &'a [String],
}

/// Check one recorded check-in against its parents, as replay writes it.
///
/// A private check-in must take a later receive record and a later date than its one
/// parent. A public check-in passes at once, because Fossil's rules check it. A private
/// check-in must also change a file against its parent, unless it is the first check-in of a branch, which
/// may keep the tree of its parent, as `branch new` writes it. It must be the canonical
/// manifest of its own parent, files, user, comment, date and branch. A file of the
/// parent that the check-in leaves out is a removal, as after `fossil rm`. The full
/// proof checks each check-in this way, and a commit checks each tip.
///
/// The manifest is canonical when the SHA3-256 of the manifest that replay builds is
/// its name. Its bytes were checked against that name when they were read, so the
/// check needs no copy of them. Gossil names each manifest with SHA3-256, also in a
/// repository whose hash policy is SHA1, and the walk refuses a manifest with another
/// name with `recording manifest hash policy` before this check.
/// # Arguments
/// * `read` - The facts of the check-in, and the length of its manifest.
/// * `parents` - Its parents.
/// * `work` - The ledger of the operation.
/// * `width` - The largest manifest that the build may make.
/// # Returns
/// Success when the check-in is the one that replay would write.
/// # Errors
/// Refuses each difference, exhausted work and a manifest that cannot be built.
fn check_recorded_commit(
    read: (&WalkedCommit, usize),
    parents: Parents<'_>,
    work: &mut Budget,
    width: usize,
) -> Result<(), StorageError> {
    let (walked, length) = read;
    // A public check-in passed the checks of Fossil when the walk read it, and the proof
    // compares its rows with the crosslink of Fossil. Fossil does not order receipts or
    // dates as Gossil does: a push brings several check-ins under one receipt, and
    // `--allow-older` writes a child older than its parent.
    if walked.fossil_rules {
        return Ok(());
    }
    let commit = &walked.commit;
    let primary = parents.primary;
    // A check-in of Gossil has one parent. Issue receipts may fall between check-ins,
    // so the chain only increases.
    ensure(parents.included.is_none(), EXACT_PARENTS)?;
    if commit.receipt <= primary.receipt {
        return Err(StorageError::state("recording exact receipt sequence"));
    }
    work.charge_decoded(
        length
            .checked_mul(4)
            .and_then(|n| n.checked_add(commit.files.len().checked_mul(512)?))
            .ok_or_else(|| StorageError::state("recording projection capacity overflow"))?,
    )?;
    let dated = commit.julian.is_finite()
        && commit.julian >= parents.root.julian
        && commit.julian > primary.julian;
    if !dated {
        return Err(StorageError::state("recording SQL parent date ordering"));
    }
    // The first check-in of a branch may keep the tree of its parent, as `branch new`
    // writes it.
    let new_branch = parents.branch.is_some_and(|branch| branch.start);
    if !new_branch
        && commit.files.len() == primary.files.len()
        && commit
            .files
            .iter()
            .zip(&primary.files)
            .all(|(a, b)| a.path == b.path && a.hash == b.hash && a.mode == b.mode)
    {
        return Err(StorageError::state(
            "recording unchanged historical commit unsupported",
        ));
    }
    // A path of the parent that the check-in leaves out is a removal, as after
    // `fossil rm`. Each manifest is a full baseline, so a removal needs no card.
    let parent = ManifestParent {
        hash: primary.hash.as_str(),
        date: primary.date.as_slice(),
    };
    let manifest_parents = match parents.branch {
        Some(branch) => {
            let start = branch
                .start
                .then_some(super::recording_manifest::BranchStart {
                    cancel: branch.cancel,
                });
            if parents.private {
                PrivateParents::Branch {
                    first: parent,
                    start,
                    close: branch.close,
                }
            } else {
                PrivateParents::Shared {
                    parent,
                    start,
                    close: branch.close,
                }
            }
        }
        None if parents.private => return Err(StorageError::state(EXACT_PARENTS)),
        None => PrivateParents::Shared {
            parent,
            start: None,
            close: false,
        },
    };
    // A tag of `commit --tag` follows the rules of a new tag, and is neither the branch
    // of the check-in nor the branch that its card cancels.
    let own = parents.branch.map_or("trunk", |named| named.name);
    let cancel = parents.branch.and_then(|named| named.cancel);
    for tag in &walked.tags {
        super::private_branch::new_tag_name(tag)?;
        let of_branch = tag == own || Some(tag.as_str()) == cancel;
        ensure(!of_branch, "recording tag of the branch of its check-in")?;
    }
    let files: Vec<_> = commit
        .files
        .iter()
        .map(|f| ManifestFile {
            path: &f.path,
            hash: &f.hash,
            mode: f.mode,
        })
        .collect();
    let actor = walked
        .user
        .as_deref()
        .ok_or_else(|| StorageError::state("recording actor missing"))?;
    let comment = walked
        .comment
        .as_deref()
        .ok_or_else(|| StorageError::state("recording comment missing"))?;
    let canonical = build_private_manifest(
        &PrivateManifestSpec {
            parents: manifest_parents,
            files: &files,
            actor,
            comment,
            date: &commit.date,
            branch: own,
            tags: &walked.tags,
            code: walked
                .code
                .first()
                .map(|(kind, value)| super::recording_manifest::CodeCard { kind: *kind, value }),
        },
        work,
        width,
    )?;
    if canonical.len() != length || native_name(&canonical, work)? != commit.hash {
        return Err(StorageError::state("recording noncanonical full manifest"));
    }
    Ok(())
}

/// Decode one exact signed integer scalar without coercion.
/// # Arguments
/// * `rows` - Provider result expected to contain one integer cell.
/// # Returns
/// The exact integer value; callers check its required domain separately.
/// # Errors
/// Refuses absent, ambiguous, NULL, real, text and malformed rows.
pub(super) fn scalar_i64(rows: &[Vec<Value>]) -> Result<i64, StorageError> {
    let [row] = rows else {
        return Err(StorageError::state("recording scalar cardinality"));
    };
    let [Value::Integer(value)] = row.as_slice() else {
        return Err(StorageError::state("recording scalar type"));
    };
    Ok(*value)
}

/// Charge exact retained SQL values after bounded scalar preflight.
/// # Arguments
/// * `values` - Complete finite values to retain or bind.
/// * `work` - Borrowed whole-operation ledger.
/// # Returns
/// Success after debiting scalar slots and exact string/blob lengths.
/// # Errors
/// Refuses arithmetic overflow and aggregate work exhaustion.
fn charge_values(values: &[Value], work: &mut Budget) -> Result<(), StorageError> {
    let mut size = values
        .len()
        .checked_mul(32)
        .ok_or_else(|| StorageError::state("recording SQL size overflow"))?;
    for value in values {
        size = size
            .checked_add(match value {
                Value::Text(s) => s.len(),
                Value::Blob(b) => b.len(),
                _ => 0,
            })
            .ok_or_else(|| StorageError::state("recording SQL size overflow"))?;
    }
    work.charge_decoded(size)
}

/// Charge the TEXT and BLOB bytes that one bounded result retains.
/// # Arguments
/// * `rows` - The validated provider result.
/// * `work` - Borrowed whole-operation ledger.
/// # Returns
/// Success after charging the exact retained variable-width bytes.
/// # Errors
/// Refuses arithmetic overflow and exhausted work.
pub(super) fn charge_retained_text(
    rows: &[Vec<Value>],
    work: &mut Budget,
) -> Result<(), StorageError> {
    let mut size = 0usize;
    for value in rows.iter().flatten() {
        size = size
            .checked_add(match value {
                Value::Text(s) => s.len(),
                Value::Blob(b) => b.len(),
                _ => 0,
            })
            .ok_or_else(|| StorageError::state("recording SQL size overflow"))?;
    }
    work.charge_decoded(size)
}

/// Read a finite SQL set, and charge it to the ledger of the operation.
/// # Arguments
/// * `tx` - The transaction of the operation.
/// * `sql` - Private fixed SELECT statement; no caller SQL is accepted.
/// * `args` - Exact bound values, charged before provider binding.
/// * `count` - Maximum complete result cardinality.
/// * `row_bytes` - Maximum sum of retained native values in one row.
/// * `work` - Borrowed cumulative operation ledger.
/// # Returns
/// Complete exact rows, never a truncated accepted set.
/// # Errors
/// Rejects invalid ceilings, excessive count or row width, budget and SQL failures.
/// The row count and a fixed capacity per row are charged before the rows are read.
/// The exact TEXT/BLOB bytes of the result are charged after it, and a row wider
/// than `row_bytes` is refused then. So the cost of a call depends on the rows that it
/// reads, not on the size of the repository.
pub(super) async fn bounded_rows(
    tx: &mut WriteTransaction<'_>,
    sql: &str,
    args: Vec<Value>,
    count: usize,
    row_bytes: usize,
    work: &mut Budget,
) -> Result<Vec<Vec<Value>>, StorageError> {
    if count == 0 || row_bytes == 0 {
        return Err(StorageError::state("recording SQL limits"));
    }
    charge_values(&args, work)?;
    let sizing = format!("SELECT count(*) FROM ({sql})");
    work.charge_decoded(
        sizing
            .len()
            .checked_add(64)
            .ok_or_else(|| StorageError::state("recording SQL overflow"))?,
    )?;
    let n = scalar_i64(&tx.query_bound(&sizing, args.clone()).await?)?;
    if n < 0 || n as u64 > count as u64 {
        return Err(StorageError::state("recording SQL count limit"));
    }
    let capacity = (n as usize)
        .checked_mul(512)
        .and_then(|v| v.checked_add(128))
        .ok_or_else(|| StorageError::state("recording SQL allocation overflow"))?;
    work.charge_decoded(capacity)?;
    charge_values(&args, work)?;
    let rows = tx.query_bound(sql, args).await?;
    validate_retained_rows(&rows, n as usize, row_bytes)?;
    charge_retained_text(&rows, work)?;
    Ok(rows)
}

/// Read at most one row by a unique key, in one statement.
///
/// [`bounded_rows`] counts the rows before it reads them. A lookup by a unique key
/// needs no count. The statement reads at most two rows, and a second row is refused.
/// So a commit that looks up the version of each of many files runs one statement for
/// each, and not two. It charges the ledger as [`bounded_rows`] does for one row.
/// # Arguments
/// * `tx` - The transaction of the operation.
/// * `sql` - Private fixed SELECT by a unique key, without a `LIMIT`.
/// * `args` - Exact bound values.
/// * `row_bytes` - Maximum sum of retained native values in the row.
/// * `work` - Borrowed cumulative operation ledger.
/// # Returns
/// No row or one row.
/// # Errors
/// Refuses a second row, a row wider than `row_bytes`, an exhausted ledger and SQL failures.
async fn unique_row(
    tx: &mut WriteTransaction<'_>,
    sql: &str,
    args: Vec<Value>,
    row_bytes: usize,
    work: &mut Budget,
) -> Result<Vec<Vec<Value>>, StorageError> {
    let limited = format!("{sql} LIMIT 2");
    work.charge_decoded(limited.len().saturating_add(640))?;
    charge_values(&args, work)?;
    let rows = tx.query_bound(&limited, args).await?;
    if rows.len() > 1 {
        return Err(StorageError::state("recording SQL count limit"));
    }
    validate_retained_rows(&rows, rows.len(), row_bytes)?;
    charge_retained_text(&rows, work)?;
    Ok(rows)
}

/// Say whether a check-in may hold a captured path, a path below `.gossil/capture/`.
///
/// The function is the one rule of captured paths in a manifest. Only a private check-in on the
/// branch `gossil-compartment/ID` of a compartment, a check-in C, may hold one. A public
/// check-in, a check-in of a private branch and a stock commit hold only tracking paths.
/// # Arguments
/// * `private` - Whether Fossil's table `private` holds the check-in.
/// * `branch` - Its value of the tag `branch`, if any.
/// # Returns
/// True for a check-in C.
pub(super) fn may_hold_captures(private: bool, branch: Option<&[u8]>) -> bool {
    private
        && branch.is_some_and(|branch| {
            branch
                .strip_prefix(super::compartment_branch::PREFIX.as_bytes())
                .is_some_and(|id| !id.is_empty())
        })
}

/// Read exactly one native integer through [`bounded_rows`].
/// # Arguments
/// * `tx` - The transaction of the operation.
/// * `sql` - Private fixed SELECT requiring exactly one integer result.
/// * `args` - Exact bound values, charged by the bounded row reader.
/// * `work` - Borrowed whole-operation ledger.
/// # Returns
/// The exact integer from one row and one cell, without coercion.
/// # Errors
/// Refuses SQL, budget, row-count, width, cardinality and native type errors.
pub(super) async fn bounded_scalar(
    tx: &mut WriteTransaction<'_>,
    sql: &str,
    args: Vec<Value>,
    work: &mut Budget,
) -> Result<i64, StorageError> {
    let rows = bounded_rows(tx, sql, args, 1, 64, work).await?;
    scalar_i64(&rows)
}

/// Reserve the two retained manifest copies before parsing a root or private commit.
/// # Arguments
/// * `bytes` - Complete manifest bytes already bounded by content admission.
/// * `work` - Original operation ledger, including earlier content and SQL work.
/// # Returns
/// Success after debiting retained copies; parser work remains a separate debit.
/// # Errors
/// Refuses size overflow or exhausted cumulative decoded work.
fn charge_manifest_retention(bytes: &[u8], work: &mut Budget) -> Result<(), StorageError> {
    work.charge_decoded(
        bytes
            .len()
            .checked_mul(2)
            .ok_or_else(|| StorageError::state("recording parser charge overflow"))?,
    )
}

/// Give the parents of a manifest as full hashes, in the order of its P card.
/// # Arguments
/// * `artifact` - The parse of the manifest.
/// # Returns
/// One or two parents.
/// # Errors
/// Refuses no parent, more than two, and a parent that is not a lowercase SHA3-256 or
/// SHA1 hash.
fn manifest_parents(
    artifact: &crate::artifact::ParsedArtifact,
) -> Result<Vec<String>, StorageError> {
    // The parser admits only hashes of 40 or 64 hexadecimal digits, of either case.
    let parents = artifact.parents();
    let lowercase = parents.iter().all(|parent| {
        parent
            .iter()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
    });
    ((1..=2).contains(&parents.len()) && lowercase)
        .then(|| {
            parents
                .iter()
                .map(|parent| String::from_utf8_lossy(parent).into_owned())
                .collect()
        })
        .ok_or(StorageError::state(EXACT_PARENTS))
}

/// Read the T cards of a new branch from a manifest.
/// # Arguments
/// * `artifact` - The parse of the manifest.
/// # Returns
/// The name of `T *branch * NAME` and the name of `T -sym-OLD *`, or `None` when the
/// manifest has no card `T *branch`.
fn branch_cards(artifact: &crate::artifact::ParsedArtifact) -> Option<BranchCards> {
    let tags = artifact.tags();
    let text = |bytes: &[u8]| String::from_utf8(bytes.to_vec()).ok();
    let name = tags.iter().find_map(|tag| {
        (tag.name().bytes == b"*branch" && tag.target().is_none())
            .then(|| tag.value().and_then(|value| text(&value.bytes)))
            .flatten()
    })?;
    let cancels: Vec<String> = tags
        .iter()
        .filter_map(|tag| {
            tag.name()
                .bytes
                .strip_prefix(b"-sym-")
                .filter(|_| tag.target().is_none())
                .and_then(text)
        })
        .collect();
    let cancel = cancels.first().cloned();
    Some(BranchCards {
        name,
        cancel,
        cancels,
    })
}

/// Give each code card of a manifest, `T +gossil-code * HASH` or `T +gossil-git * OID`
/// (CBR-02 of the compartment branches amendment).
/// # Arguments
/// * `artifact` - The parse of the manifest.
/// # Returns
/// The kind and the value of each card, in the order of the manifest. A card with no
/// value gives an empty value, which the rules refuse.
pub(super) fn code_cards(
    artifact: &crate::artifact::ParsedArtifact,
) -> Vec<(super::recording_manifest::CardKind, String)> {
    artifact
        .tags()
        .iter()
        .filter(|tag| tag.target().is_none())
        .filter_map(|tag| {
            let name = tag.name().bytes.strip_prefix(b"+")?;
            let kind =
                super::recording_manifest::CardKind::of_tag(std::str::from_utf8(name).ok()?)?;
            let value = tag
                .value()
                .map(|value| String::from_utf8_lossy(&value.bytes).into_owned())
                .unwrap_or_default();
            Some((kind, value))
        })
        .collect()
}

/// Give the name of each card `T +sym-NAME *` of `commit --tag` that a manifest holds.
/// # Arguments
/// * `artifact` - The parse of the manifest.
/// # Returns
/// The names, without `sym-`, in the order of the manifest. A name that is not UTF-8
/// is kept lossy, so the canonical manifest that the walk builds differs.
pub(super) fn plain_tags(artifact: &crate::artifact::ParsedArtifact) -> Vec<String> {
    artifact
        .tags()
        .iter()
        .filter(|tag| tag.target().is_none())
        .filter_map(|tag| tag.name().bytes.strip_prefix(b"+sym-"))
        .map(|name| String::from_utf8_lossy(name).into_owned())
        .collect()
}

/// Check that a public check-in that stock Fossil added has only the cards that the
/// walk and the replay read.
///
/// A check-in of stock Fossil is valid shared history when its cards are those of
/// `fossil commit` on a shared branch, which are C, D, F, P, Q, R, T, U and Z. Its P
/// card names one or two parents, and a merge names a second. Its Q cards name the
/// check-ins of a cherry-pick or a backout. Its T cards are those of a new branch, a
/// close and the tags of `fossil commit --tag`. The parser has checked the grammar and
/// the Z card, so this check names the first card that Gossil does not read. It also
/// refuses a branch whose name starts with `gossil-private/`, a prefix that Gossil
/// reserves.
/// # Arguments
/// * `artifact` - The parse of the manifest.
/// * `hash` - The hash of the check-in, for the message.
/// # Returns
/// Success when the walk reads every card.
/// # Errors
/// Refuses another kind of artifact, a delta manifest, an N card, a merge that renames
/// a file, a branch whose name starts with `gossil-private/` and another T card, each
/// with a message that names it.
pub(super) fn check_foreign_manifest(
    artifact: &crate::artifact::ParsedArtifact,
    hash: &str,
) -> Result<(), StorageError> {
    let refuse = |what: &str| {
        Err(StorageError::state(format!(
            "{} {what}, which this build does not read. {}",
            foreign_subject(artifact, hash),
            FOREIGN_RECOVERY
        )))
    };
    if artifact.artifact_type() != crate::artifact::ArtifactType::Manifest {
        return refuse("is not a check-in");
    }
    if artifact.baseline().is_some() {
        return refuse("is a delta manifest with a B card");
    }
    if artifact.mimetype().is_some() {
        return refuse("has an N card");
    }
    if artifact.parents().len() > 1
        && artifact
            .files()
            .iter()
            .any(|file| file.prior_name().is_some())
    {
        return refuse("is a merge that renames a file");
    }
    let branch = branch_cards(artifact).map(|cards| cards.name);
    if branch
        .as_deref()
        .is_some_and(|name| name.starts_with("gossil-private/"))
    {
        return refuse("starts a branch whose name starts with gossil-private/");
    }
    for tag in artifact.tags() {
        let name = &tag.name().bytes;
        let own = tag.target().is_none();
        let known = own
            && (name.as_slice() == b"*branch"
                || name.as_slice() == b"+closed"
                || name.starts_with(b"-sym-")
                || (name.starts_with(b"+sym-") && tag.value().is_none())
                || branch
                    .as_deref()
                    .is_some_and(|branch| name.as_slice() == format!("*sym-{branch}").as_bytes()));
        if !known {
            return refuse(&format!("has the card T {}", String::from_utf8_lossy(name)));
        }
    }
    Ok(())
}

/// Tell whether a stored `mtime` of a check-in event is one that Fossil's `time_fudge`
/// may write.
///
/// A crosslink of stock Fossil, such as that of a push or a pull, notes each child
/// dated less than two seconds after its parent. At its end it writes the `mtime` of
/// each such parent again, while it still equals `omtime`. The new value is Fossil's
/// own sum of the date of the D card. When the child is dated at or before the
/// parent, the new value is 25 ms before the child. Fossil repeats this in at most 30
/// rounds, each of the window of two seconds and the step of 25 ms. It never changes
/// `omtime`.
/// # Arguments
/// * `stored` - The stored `mtime`.
/// * `julian` - The Julian day of the D card of the check-in.
/// # Returns
/// True for a date near the D card, or below it by at most 30 rounds.
pub(super) fn fudged_date(stored: &Value, julian: f64) -> bool {
    /// `AGE_FUDGE_WINDOW` of Fossil's `manifest.c`, two seconds.
    const WINDOW: f64 = 2.0 / 86_400.0;
    /// `AGE_ADJUST_INCREMENT` of Fossil's `manifest.c`, 25 ms.
    const INCREMENT: f64 = 25.0 / 86_400_000.0;
    /// The most rounds of the loop of `manifest_crosslink_end`.
    const ROUNDS: f64 = 30.0;
    near_date(stored, julian)
        || matches!(stored, Value::Real(day) if *day < julian && julian - day <= ROUNDS * (WINDOW + INCREMENT))
}

/// Tell whether a stored date of stock Fossil is the Julian day of a D card.
///
/// Fossil sums the parts of a date in its own order, so its stored value can differ
/// from that of Gossil in the last bits. A difference under 1e-8 of a day, under a
/// millisecond, is the same date.
/// # Arguments
/// * `stored` - The stored value.
/// * `julian` - The Julian day of the D card.
/// # Returns
/// True for a real or an integer within 1e-8 of the day.
pub(super) fn near_date(stored: &Value, julian: f64) -> bool {
    // A date of noon UTC is a whole Julian day, which SQLite stores as an integer.
    #[allow(clippy::cast_precision_loss)]
    match stored {
        Value::Real(stored) => (stored - julian).abs() < 1.0e-8,
        Value::Integer(stored) => (*stored as f64 - julian).abs() < 1.0e-8,
        _ => false,
    }
}

/// The recovery that a refusal of an artifact of stock Fossil names.
pub(super) const FOREIGN_RECOVERY: &str = "Restore the backup that you made before the push or the stock command with gos v backup --repository REPO --restore BACKUP. A stock clone that holds the artifact sends it again on its next push: there, remove it with fossil purge checkins and its hash for a check-in, or fossil purge artifacts and its hash for another artifact, then make the change again with the commands that the section \"Public artifacts that stock Fossil adds\" of docs/vcs.md lists. The restore writes the restore guard, so before a public commit, check the working files with gos v backup --repository REPO --restore-done and clear the guard with --yes";

/// The recovery that the refusal of private content that stock Fossil made public names.
pub(super) const EXPOSED_RECOVERY: &str = "Do not push this file. Restore the backup that you made before the push with gos v backup --repository REPO --restore BACKUP, and in each stock clone that holds the check-in, run fossil purge checkins with its hash; if the bytes are meant to be public, commit the working file in a working copy on a shared branch of that backup. The restore writes the restore guard, so before a public commit, check the working files with gos v backup --repository REPO --restore-done and clear the guard with --yes";

/// The recovery from private bytes that a check-in of stock Fossil made public. Fossil
/// makes public each file that a public check-in names, also when the sender held
/// only its hash, so the file cannot show that the bytes came from outside.
pub(super) const CHECKIN_RECOVERY: &str = "Do not push this file. This build has no command that removes a stock check-in, so restore the backup that you made before the pull, the push or the stock command with gos v backup --repository REPO --restore BACKUP, and in each stock clone that holds the check-in, run fossil purge checkins with its hash. If the bytes are meant to be public, commit the working file in a working copy on a shared branch of that backup; a stock check-in of the same bytes is then admitted. The restore writes the restore guard, so before a public commit, check the working files with gos v backup --repository REPO --restore-done and clear the guard with --yes";

/// The recovery from private content that stock Fossil made public in place, as
/// `fossil publish` does.
pub(super) const PUBLISHED_RECOVERY: &str = "Do not push this file. Restore the backup that you made before you ran stock Fossil on it with gos v backup --repository REPO --restore BACKUP, and make content public only with gos, such as with a commit on trunk, gos v tag add --scope shared or gos v source publish. The restore writes the restore guard, so before a public commit, check the working files with gos v backup --repository REPO --restore-done and clear the guard with --yes";

/// The first public artifact that shows private data in the rows of Fossil, the part
/// of [`WriteTransaction::refuse_exposed`] that SQL reads. Each row gives the RID and
/// the rule: 2 a parent, 3 a Q card, 4 a file, 5 a row of the private ledger whose
/// artifact is no longer in the table `private`, 6 a `tkt-` tag of a private task or
/// project, which stock `fossil ticket change` writes, and 7 a row of the private
/// ledger that names no artifact. Rule 5 admits the empty file, whose bytes show
/// nothing, and a phantom, which holds no bytes. It refuses each other artifact. A
/// stock `fossil publish` takes it out of `private`, and so does the crosslink of a
/// public check-in that names its bytes, because Fossil makes public each file that a
/// public check-in names, also when the sender held only its hash.
///
/// After the RID and the rule, each row gives the hash of the artifact, and the hash
/// that it names or the hash of the public check-in that holds it. Then it gives the kind
/// of that named artifact, the user and the date of the artifact or of that check-in,
/// and the kind of the artifact. A rule that names a private hash comes before rule 5
/// for one artifact.
const EXPOSED_ARTIFACT: &str = "WITH exposed(rule,rid,named) AS (SELECT 2,l.cid,l.pid FROM plink l WHERE l.pid IN(SELECT rid FROM private) AND l.cid NOT IN(SELECT rid FROM private) UNION ALL SELECT 3,q.childid,q.parentid FROM cherrypick q WHERE q.parentid IN(SELECT rid FROM private) AND q.childid NOT IN(SELECT rid FROM private) UNION ALL SELECT 4,m.mid,m.fid FROM mlink m WHERE m.fid>0 AND m.fid IN(SELECT rid FROM private) AND m.mid NOT IN(SELECT rid FROM private) UNION ALL SELECT 5,b.rid,(SELECT m.mid FROM mlink m JOIN event c ON c.objid=m.mid AND c.type='ci' WHERE m.fid=b.rid AND m.mid NOT IN(SELECT rid FROM private) ORDER BY m.mid LIMIT 1) FROM g_private_ledger g JOIN blob b ON b.rid=g.rid WHERE b.size>0 AND b.rid NOT IN(SELECT rid FROM private) UNION ALL SELECT 7,g.rid,NULL FROM g_private_ledger g WHERE NOT EXISTS(SELECT 1 FROM blob b WHERE b.rid=g.rid) UNION ALL SELECT 6,x.rid,(SELECT y.rid FROM tagxref y WHERE y.tagid=x.tagid AND y.rid IN(SELECT rid FROM private) ORDER BY y.rid LIMIT 1) FROM tagxref x JOIN tag t ON t.tagid=x.tagid WHERE t.tagname GLOB 'tkt-*' AND x.rid NOT IN(SELECT rid FROM private) AND EXISTS(SELECT 1 FROM tagxref y WHERE y.tagid=x.tagid AND y.rid IN(SELECT rid FROM private))) SELECT x.rid,x.rule,CAST(coalesce(a.uuid,'') AS BLOB),CAST(coalesce(n.uuid,'') AS BLOB),CAST(CASE WHEN EXISTS(SELECT 1 FROM event t WHERE t.objid=x.named AND t.type='ci') THEN 'check-in' WHEN x.rule=4 THEN 'file' ELSE 'artifact' END AS BLOB),CAST(coalesce(e.user,'') AS BLOB),CAST(coalesce(datetime(e.mtime),'') AS BLOB),CAST(CASE WHEN e.type='ci' THEN 'check-in' ELSE 'artifact' END AS BLOB) FROM exposed x LEFT JOIN blob a ON a.rid=x.rid LEFT JOIN blob n ON n.rid=x.named LEFT JOIN event e ON e.objid=CASE WHEN x.rule=5 THEN x.named ELSE x.rid END ORDER BY x.rid,x.rule LIMIT 1";

/// Refuse a public check-in whose Q card names a private check-in, for a read that
/// walks no line. The walk of a read refuses the same card when it parses the
/// check-in. This function finds the card in `cherrypick`, where Fossil puts each Q card.
/// # Arguments
/// * `tx` - The read transaction.
/// * `work` - The budget of the read.
/// # Returns
/// Success when no public check-in names a private one in a Q card.
/// # Errors
/// Refuses the first such check-in by its hash and the hash that it names, and
/// returns each error of the query.
pub(super) async fn refuse_private_cherrypick(
    tx: &mut WriteTransaction<'_>,
    work: &mut Budget,
) -> Result<(), StorageError> {
    let rows = bounded_rows(
        tx,
        "SELECT CAST(cb.uuid AS BLOB),CAST(pb.uuid AS BLOB) FROM cherrypick c JOIN blob cb ON cb.rid=c.childid JOIN blob pb ON pb.rid=c.parentid WHERE c.parentid IN(SELECT rid FROM private) AND c.childid NOT IN(SELECT rid FROM private) LIMIT 1",
        vec![],
        1,
        4096,
        work,
    )
    .await?;
    if let Some(row) = rows.first() {
        const SHAPE: &str = "cherry-pick shape";
        let [child, target] = columns(row, SHAPE)?;
        let (child, target) = (text_value(child, SHAPE)?, text_value(target, SHAPE)?);
        return Err(StorageError::state(format!(
            "the public check-in {child} names the private check-in {target} in a cherry-pick Q card, so a push from this file would send that hash. {EXPOSED_RECOVERY}"
        )));
    }
    Ok(())
}

/// Name a public artifact, which Fossil's rules check, by its hash, its user and its date.
/// # Arguments
/// * `artifact` - The parse of the artifact.
/// * `hash` - Its hash.
/// # Returns
/// A phrase such as `the public check-in 1234 (by bob, 2026-12-02T09:00:00)`.
pub(super) fn foreign_subject(artifact: &crate::artifact::ParsedArtifact, hash: &str) -> String {
    let kind = match artifact.artifact_type() {
        crate::artifact::ArtifactType::Manifest => "check-in",
        crate::artifact::ArtifactType::Control => "control artifact",
        _ => "artifact",
    };
    let user = artifact
        .user()
        .map(|user| String::from_utf8_lossy(&user.bytes).into_owned())
        .unwrap_or_default();
    let date = artifact.date_token().map_or_else(String::new, |date| {
        String::from_utf8_lossy(date).into_owned()
    });
    format!("the public {kind} {hash} (by {user}, {date})")
}

/// Say whether a manifest has the card `T +closed *` of `commit --close`.
/// # Arguments
/// * `artifact` - The parse of the manifest.
/// # Returns
/// True when it has the card.
fn closes(artifact: &crate::artifact::ParsedArtifact) -> bool {
    artifact
        .tags()
        .iter()
        .any(|tag| tag.name().bytes == b"+closed" && tag.target().is_none())
}

/// Count one check-in of a walk, and refuse a check-in that the walk saw before or
/// the root.
/// # Arguments
/// * `seen` - The check-ins that the walk saw.
/// * `hash` - The check-in.
/// * `root` - The hash of the shared root.
/// # Returns
/// Success when the check-in is new.
/// # Errors
/// Refuses a repeated check-in and the root as a cycle.
fn first_visit(seen: &mut BTreeSet<String>, hash: &str, root: &str) -> Result<(), StorageError> {
    (seen.insert(hash.to_owned()) && hash != root)
        .then_some(())
        .ok_or(StorageError::state("recording history cycle"))
}

/// Check that a complete walk saw the version that the checkout is at.
/// # Arguments
/// * `complete` - Whether the walk reached the shared root.
/// * `current` - The version that the checkout is at, if any.
/// * `seen` - The check-ins that the walk saw.
/// # Returns
/// Success when the walk is not complete, when the checkout is at no version, or
/// when the walk saw the version.
/// # Errors
/// Refuses a complete walk that did not see the version.
fn current_on_line(
    complete: bool,
    current: Option<&String>,
    seen: &BTreeSet<String>,
) -> Result<(), StorageError> {
    (!complete || current.is_none_or(|head| seen.contains(head)))
        .then_some(())
        .ok_or(StorageError::state(
            "recording checkout head is not a check-in of the history",
        ))
}

/// Check the length of a walk against the generation and pending counters.
/// Each update adds 1 to a generation and adds no check-in, so a history never
/// holds more check-ins that Gossil wrote than the bound. The bound is the sum of
/// the generations of all checkouts, closed ones included. A stock check-in does
/// not count. A generation above 0 needs a check-in,
/// because an update before the first check-in has nothing to do.
/// # Arguments
/// * `walk` - Whether the walk is complete, and the number of check-ins it read.
/// * `counters` - The bound, and the pending version and the
///   generation of the selected checkout.
/// * `whole` - Whether the walk read more than the tips and their parents.
/// # Returns
/// Success when the counters admit the walk.
/// # Errors
/// Refuses counters that the walk contradicts.
fn walk_fits_counters(
    walk: (bool, usize),
    counters: (i64, i64, i64),
    whole: bool,
) -> Result<(), StorageError> {
    let ((complete, read), (bound, pending, generation)) = (walk, counters);
    let refused =
        (complete && bound > 0 && read == 0) || (whole && read > 0 && pending < generation);
    (!refused)
        .then_some(())
        .ok_or(StorageError::state(MISMATCH))
}

/// Refuse a leaf that no branch of Gossil may have: a private leaf of `trunk`, a leaf
/// of a `gossil-private/` name, or a leaf with no branch.
/// # Arguments
/// * `hash` - The hash of the leaf.
/// * `branch` - Its branch, or `None` when it has no `branch` tag.
/// * `private` - True when the leaf is private.
/// # Returns
/// The refusal, which names the branch and the check-in.
fn other_branch(hash: &str, branch: Option<&str>, private: bool) -> String {
    let scope = if private { "private" } else { "shared" };
    match branch {
        Some(branch) if !private && branch.starts_with("gossil-private/") => format!(
            "the shared check-in {hash} is a leaf of the branch {branch:?}, which no shared check-in may have, since Gossil reserves the prefix gossil-private/; stock fossil commit --branch or fossil branch new with that name writes it. {FOREIGN_RECOVERY}"
        ),
        Some(branch) => format!(
            "the {scope} check-in {hash} is a leaf of the branch {branch:?}, which no {scope} check-in may have"
        ),
        None => format!("recording {scope} check-in {hash} is a leaf with no branch"),
    }
}

/// Give the only parent of a check-in of `trunk`.
/// # Arguments
/// * `parents` - The parents of its P card.
/// # Returns
/// The parent.
/// # Errors
/// Refuses a shared check-in with two parents, which a merge on trunk writes.
fn shared_parent(parents: &[String]) -> Result<&str, StorageError> {
    match parents {
        [parent] => Ok(parent),
        _ => Err(StorageError::state(EXACT_PARENTS)),
    }
}

/// Require the immutable shared root to have neither files nor parents.
/// # Arguments
/// * `root` - Native parsed artifact; outer admission owns its identity and authority.
/// # Returns
/// Success for the empty-root shape used by this recording family.
/// # Errors
/// Refuses any file or parent; this predicate grants no repository authority.
fn require_empty_shared_root(root: &crate::artifact::ParsedArtifact) -> Result<(), StorageError> {
    if !root.files().is_empty() || !root.parents().is_empty() {
        return Err(StorageError::state("recording requires empty immutable S"));
    }
    Ok(())
}

/// Validate the complete retained result against its preflight count and width.
/// # Arguments
/// * `rows` - Already bounded provider result; this helper performs no allocation.
/// * `count` - Exact count observed before the caller charged retention capacity.
/// * `row_bytes` - Maximum total bytes in each retained row.
/// # Returns
/// Success for exact cardinality and bounded native values.
/// # Errors
/// Rejects changed cardinality, width overflow and over-wide rows.
pub(super) fn validate_retained_rows(
    rows: &[Vec<Value>],
    count: usize,
    row_bytes: usize,
) -> Result<(), StorageError> {
    if rows.len() != count {
        return Err(StorageError::state("recording SQL changed"));
    }
    for row in rows {
        let mut width = 0usize;
        for v in row {
            width = width
                .checked_add(match v {
                    Value::Text(s) => s.len(),
                    Value::Blob(b) => b.len(),
                    _ => 8,
                })
                .ok_or_else(|| StorageError::state("recording SQL row overflow"))?;
        }
        if width > row_bytes {
            return Err(StorageError::state("recording SQL width limit"));
        }
    }
    Ok(())
}

/// Decode complete count, maximum-width and total-byte preflight facts.
/// # Arguments
/// * `rows` - Fixed aggregate query output, decoded without coercion.
/// * `limits` - The operation's existing parser and content ceilings.
/// # Returns
/// Exact nonnegative retained text size, before the caller debits its ledger.
/// # Errors
/// Rejects ambiguous rows, wrong types, negative facts and exceeded ceilings.
fn preflight_text_total(rows: &[Vec<Value>], limits: AdmissionLimits) -> Result<i64, StorageError> {
    let [row] = rows else {
        return Err(StorageError::state("recording text preflight cardinality"));
    };
    let [
        Value::Integer(n),
        Value::Integer(width),
        Value::Integer(total),
    ] = row.as_slice()
    else {
        return Err(StorageError::state("recording text preflight type"));
    };
    if *n < 0
        || *width < 0
        || *total < 0
        || *n as u64 > limits.parser.entries as u64
        || *width as u64 > limits.parser.input_bytes as u64
        || *total as u64 > limits.content.max_total_decoded_bytes
    {
        return Err(StorageError::state("recording text preflight limit"));
    }
    Ok(*total)
}

/// Refuse a native name that is not 40 or 64 lowercase hexadecimal digits.
/// # Arguments
/// * `name` - The name.
/// # Returns
/// Success for a full canonical native name.
/// # Errors
/// Refuses any other name.
fn native_name_grammar(name: &str) -> Result<(), StorageError> {
    if !matches!(name.len(), 40 | 64)
        || !name
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(StorageError::state("recording native name grammar"));
    }
    Ok(())
}

/// Decode one native identity, stored full or as a delta, after the fixed filtered query.
/// # Arguments
/// * `rows` - Exact RID and receive-ID result; SQL filters remain the caller's duty.
/// # Returns
/// Positive native content and provenance identities.
/// # Errors
/// Rejects missing/ambiguous content, malformed row shape and nonpositive IDs.
fn content_identity(rows: &[Vec<Value>]) -> Result<(i64, i64), StorageError> {
    let [row] = rows else {
        return Err(StorageError::state("recording full content unavailable"));
    };
    let [Value::Integer(rid), Value::Integer(receipt)] = row.as_slice() else {
        return Err(StorageError::state("recording content identity"));
    };
    if *rid <= 0 || *receipt <= 0 {
        return Err(StorageError::state("recording content identity"));
    }
    Ok((*rid, *receipt))
}

/// Borrow decoded checkout facts from the same bounded provider result.
struct CheckoutFacts<'a> {
    /// Exact sole checkout identity.
    checkout_id: &'a String,
    /// Owned cursor matching the replay's existing ownership contract.
    cursor: Option<String>,
    /// Nonnegative private generation.
    generation: &'a i64,
    /// Nonnegative pending mutation counter.
    pending: &'a i64,
}

/// Decode the sole checkout's selected head and monotone counters.
/// # Arguments
/// * `rows` - Complete fixed four-column checkout query.
/// # Returns
/// Borrowed checkout/counters and the same owned optional head used by replay.
/// # Errors
/// Rejects absent/multiple rows, malformed types and negative counters.
fn checkout_facts(rows: &[Vec<Value>]) -> Result<CheckoutFacts<'_>, StorageError> {
    let [row] = rows else {
        return Err(StorageError::state("recording sole checkout required"));
    };
    let [
        Value::Text(checkout_id),
        head,
        Value::Integer(generation),
        Value::Integer(pending),
    ] = row.as_slice()
    else {
        return Err(StorageError::state("recording checkout shape"));
    };
    if *generation < 0 || *pending < 0 {
        return Err(StorageError::state("recording counters"));
    }
    let cursor = match head {
        Value::Null => None,
        Value::Text(s) => Some(s.clone()),
        _ => return Err(StorageError::state("recording head type")),
    };
    Ok(CheckoutFacts {
        checkout_id,
        cursor,
        generation,
        pending,
    })
}

/// Check and hash exact native receipt conversions without replacing the witness.
/// # Arguments
/// * `rows` - Complete four-column quote/date conversion query output.
/// * `receipt` - Previously checked exact witness used for this query.
/// * `work` - The caller's existing ledger, debited before hashing each value.
/// # Returns
/// Canonical witness and checksum with native first-NUL termination semantics.
/// # Errors
/// Rejects missing/ambiguous rows, wrong width, unavailable conversions and budget exhaustion.
fn fingerprint_from_conversion(
    rows: &[Vec<Value>],
    receipt: i64,
    work: &mut Budget,
) -> Result<String, StorageError> {
    let [row] = rows else {
        return Err(StorageError::state("recording fingerprint receipt missing"));
    };
    if row.len() != 4 {
        return Err(StorageError::state("recording fingerprint receipt shape"));
    }
    let mut checksum = crate::artifact_checksum::Md5Checksum::new();
    for value in row {
        let Value::Blob(bytes) = value else {
            return Err(StorageError::state(
                "recording fingerprint conversion unavailable",
            ));
        };
        work.charge_decoded(
            bytes
                .len()
                .checked_mul(2)
                .ok_or_else(|| StorageError::state("recording parser charge overflow"))?,
        )?;
        checksum.update(bytes.split(|b| *b == 0).next().unwrap());
    }
    work.charge_decoded(64)?;
    Ok(format!(
        "{receipt}/{}",
        crate::content_hash::hex(&checksum.finish())
    ))
}
/// Borrow exact tracked scalar fields after the caller's SQL preflight.
struct TrackedFacts<'a> {
    /// Contiguous tracked inventory identity.
    id: &'a i64,
    /// Exact retained pathname.
    path: &'a String,
    /// Existing native content identity, or zero for a new path.
    rid: &'a i64,
    /// Native executable mode.
    mode: &'a i64,
    /// 1 when `rm` marked the path for the next commit, else 0.
    removed: &'a i64,
}

/// Decode one fixed tracked row without coercion or allocation.
/// # Arguments
/// * `row` - ID, pathname, content identity, executable-mode and removal values.
/// # Returns
/// Borrowed typed facts for the unchanged namespace and manifest checks.
/// # Errors
/// Rejects missing/extra columns and any wrong native type.
fn tracked_facts(row: &[Value]) -> Result<TrackedFacts<'_>, StorageError> {
    let [
        Value::Integer(id),
        Value::Text(path),
        Value::Integer(rid),
        Value::Integer(mode),
        Value::Integer(removed),
    ] = row
    else {
        return Err(StorageError::state("recording tracked row type"));
    };
    Ok(TrackedFacts {
        id,
        path,
        rid,
        mode,
        removed,
    })
}

/// Hash opaque captured bytes with the initialized native SHA3 policy.
/// # Arguments
/// * `bytes` - Complete file or canonical manifest bytes.
/// * `work` - Borrowed cumulative ledger.
/// # Returns
/// Lowercase 64-byte native SHA3-256 name.
/// # Errors
/// Refuses work exhaustion or unavailable hashing.
pub(super) fn native_name(bytes: &[u8], work: &mut Budget) -> Result<String, StorageError> {
    work.charge_decoded(
        bytes
            .len()
            .checked_add(64)
            .ok_or_else(|| StorageError::state("recording hash overflow"))?,
    )?;
    let digest = crate::content_hash::sha3(bytes, 256)
        .ok_or_else(|| StorageError::state("recording native hash unavailable"))?;
    Ok(crate::content_hash::hex(&digest))
}

/// Parse native bytes while debiting both cumulative ledgers before allocation.
/// # Arguments
/// * `tx` - Existing reserved transaction, also the selected native date provider.
/// * `bytes` - Complete bounded manifest bytes.
/// * `parse` - Caller-owned remaining parser compartments, never reset here.
/// * `work` - Caller-owned operation budget covering parser retention and SQL dates.
/// # Returns
/// A validated owned artifact with actual usage subtracted from parser allowance.
/// # Errors
/// Refuses malformed content, exhausted aggregate compartments or provider failures.
/// The parser's per-call owned ceiling is additionally capped to a finite
/// conservative input-derived capacity, charged before it allocates any output.
pub(super) async fn parse_recording_budgeted(
    tx: &mut WriteTransaction<'_>,
    bytes: &[u8],
    parse: &mut ParseWork,
    work: &mut Budget,
) -> Result<crate::artifact::ParsedArtifact, StorageError> {
    let remaining = charge_recording_parse(bytes.len(), parse, work)?;
    let result = async {
        let (artifact, usage) =
            crate::artifact::parse_artifact_with_usage(bytes, remaining, &super::OwnerDates(tx))
                .await
                .map_err(|e| StorageError::caused("recording native artifact validation", e))?;
        parse.charge(usage)?;
        Ok(artifact)
    }
    .await;
    tx.record(result)
}

/// Parse one native artifact that the caller gives up, under the same charges as
/// [`parse_recording_budgeted`].
///
/// The artifact keeps `bytes` in place of a copy, so the parse of a large manifest
/// holds one copy of it, and not two.
/// # Arguments
/// * `tx` - Live provider transaction used for native date conversion.
/// * `bytes` - Complete exact artifact bytes, which the artifact keeps.
/// * `parse` - Shared cumulative parser ledger.
/// * `work` - Shared total content/SQL/hash ledger.
/// # Returns
/// The parsed artifact after both ledgers accept the charge.
/// # Errors
/// Refuses what [`parse_recording_budgeted`] refuses.
pub(super) async fn parse_owned_recording_budgeted(
    tx: &mut WriteTransaction<'_>,
    bytes: Vec<u8>,
    parse: &mut ParseWork,
    work: &mut Budget,
) -> Result<crate::artifact::ParsedArtifact, StorageError> {
    let remaining = charge_recording_parse(bytes.len(), parse, work)?;
    let result = async {
        let (artifact, usage) = crate::artifact::parse_owned_artifact_with_usage(
            bytes,
            remaining,
            &super::OwnerDates(tx),
        )
        .await
        .map_err(|e| StorageError::caused("recording native artifact validation", e))?;
        parse.charge(usage)?;
        Ok(artifact)
    }
    .await;
    tx.record(result)
}

/// Charge the parse of one artifact, and give the parser ceilings that remain.
/// # Arguments
/// * `length` - The bytes of the artifact.
/// * `parse` - Shared cumulative parser ledger.
/// * `work` - Shared total content/SQL/hash ledger.
/// # Returns
/// The parser ceilings of the parse.
/// # Errors
/// Refuses an overflow and an exhausted ledger.
fn charge_recording_parse(
    length: usize,
    parse: &ParseWork,
    work: &mut Budget,
) -> Result<crate::artifact::ParseLimits, StorageError> {
    let capacity = length
        .checked_mul(64)
        .and_then(|n| n.checked_add(4096))
        .ok_or_else(|| StorageError::state("recording parser capacity overflow"))?;
    let mut remaining = parse.remaining;
    remaining.owned_bytes = remaining.owned_bytes.min(capacity);
    work.charge_decoded(
        length
            .checked_add(remaining.owned_bytes)
            .and_then(|n| n.checked_add(256))
            .ok_or_else(|| StorageError::state("recording parser charge overflow"))?,
    )?;
    Ok(remaining)
}

impl WriteTransaction<'_> {
    /// Charge one mutation and its bound material before invoking the provider.
    /// # Arguments
    /// * `sql` - Private fixed native mutation.
    /// * `args` - Complete bound inputs.
    /// * `work` - Borrowed whole-operation ledger.
    /// # Returns
    /// Exact provider affected-row count.
    /// # Errors
    /// Refuses budget, SQL and latched transaction failures.
    pub(super) async fn recording_execute(
        &mut self,
        sql: &'static str,
        args: Vec<Value>,
        work: &mut Budget,
    ) -> Result<u64, StorageError> {
        work.charge_decoded(sql.len())?;
        charge_values(&args, work)?;
        self.execute_bound(sql, args).await
    }

    /// Execute one fixed recording statement once for each list of values, through one
    /// prepared statement, after charging the SQL and every value.
    /// # Arguments
    /// * `sql` - Fixed internal parameterized SQL statement.
    /// * `rows` - The values of each execution.
    /// * `work` - Borrowed cumulative operation allowance.
    /// # Returns
    /// The count of changed rows of each execution, in order.
    /// # Errors
    /// Refuses exhausted work and SQL failures.
    pub(super) async fn recording_execute_each(
        &mut self,
        sql: &'static str,
        rows: Vec<Vec<Value>>,
        work: &mut Budget,
    ) -> Result<Vec<u64>, StorageError> {
        for values in &rows {
            work.charge_decoded(sql.len())?;
            charge_values(values, work)?;
        }
        self.execute_each(sql, rows).await
    }

    /// Bound every family-owned variable-width field before retaining SQL rows.
    /// # Arguments
    /// * `limits` - Finite parser and native content ceilings.
    /// * `work` - Borrowed cumulative operation allowance.
    /// # Returns
    /// Success when all supported native/local text is bounded and scalar shapes fit.
    /// # Errors
    /// Rejects excess rows/text, malformed native types and SQL failures.
    pub(super) async fn recording_preflight(
        &mut self,
        limits: AdmissionLimits,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        let max = limits.parser.input_bytes;
        if max == 0 || limits.parser.entries == 0 {
            return Err(StorageError::state("recording admission limits"));
        }
        // Aggregate raw-byte sums use BLOB casts, preserving embedded NUL bytes.
        // Each table is enumerated, so a small sampled manifest cannot hide a
        // giant foreign row behind a later rejection.
        for (table, fields) in [
            ("blob", "coalesce(length(CAST(uuid AS BLOB)),0)"),
            (
                "event",
                "coalesce(length(CAST(type AS BLOB)),0)+coalesce(length(CAST(user AS BLOB)),0)+coalesce(length(CAST(comment AS BLOB)),0)+coalesce(length(CAST(euser AS BLOB)),0)+coalesce(length(CAST(ecomment AS BLOB)),0)+coalesce(length(CAST(bgcolor AS BLOB)),0)+coalesce(length(CAST(brief AS BLOB)),0)",
            ),
            ("filename", "coalesce(length(CAST(name AS BLOB)),0)"),
            ("tag", "coalesce(length(CAST(tagname AS BLOB)),0)"),
            ("tagxref", "coalesce(length(CAST(value AS BLOB)),0)"),
            (
                "g_vfile",
                "coalesce(length(CAST(pathname AS BLOB)),0)+coalesce(length(CAST(checkout_id AS BLOB)),0)+coalesce(length(CAST(origname AS BLOB)),0)+coalesce(length(CAST(mhash AS BLOB)),0)",
            ),
            (
                "rcvfrom",
                "coalesce(length(CAST(uid AS BLOB)),0)+coalesce(length(CAST(mtime AS BLOB)),0)+coalesce(length(CAST(nonce AS BLOB)),0)+coalesce(length(CAST(ipaddr AS BLOB)),0)",
            ),
            (
                "g_vvar",
                "coalesce(length(CAST(name AS BLOB)),0)+coalesce(length(CAST(value AS BLOB)),0)+coalesce(length(CAST(checkout_id AS BLOB)),0)",
            ),
        ] {
            let sql = format!(
                "SELECT count(*),coalesce(max({fields}),0),coalesce(sum({fields}),0) FROM {table}"
            );
            work.charge_decoded(sql.len() + 96)?;
            let rows = self.query_bound(&sql, vec![]).await?;
            let total = preflight_text_total(&rows, limits)?;
            work.charge_decoded(
                usize::try_from(total)
                    .map_err(|_| StorageError::state("recording text overflow"))?,
            )?;
        }
        Ok(())
    }

    /// Resolve an existing native identity, full or a delta, and read its verified bytes.
    /// # Arguments
    /// * `principal` - Authenticated local owner.
    /// * `name` - Exact full canonical native name.
    /// * `work` - The same operation ledger used by capture and projections.
    /// # Returns
    /// Exact RID, receipt and verified bytes.
    /// # Errors
    /// Refuses missing, phantom, shunned or corrupt content, loops, malformed identities
    /// and bounds.
    pub(super) async fn recorded_content(
        &mut self,
        principal: &Principal,
        name: &str,
        work: &mut Budget,
    ) -> Result<(i64, i64, Vec<u8>), StorageError> {
        let (rid, receipt) = self.recorded_identity(name, work).await?;
        let bytes = self
            .read_recording_content_budget(principal, name, work)
            .await?;
        Ok((rid, receipt, bytes))
    }

    /// Read the content of a native name, as [`Self::recorded_content`] does, without
    /// checking the principal again for each artifact.
    ///
    /// A loop over many artifacts checks the principal once, before its first read,
    /// with [`Self::validate_recording_principal_budgeted`]. The transaction writes
    /// nothing between that check and the reads, so the policy tables stay the ones that
    /// the check read. Each read still finds the row and proves its chain.
    /// # Arguments
    /// * `name` - Exact full canonical native name.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The verified bytes.
    /// # Errors
    /// Refuses a malformed name, a missing, phantom or malformed row, unavailable or
    /// corrupt content, exhausted work and SQL failures.
    pub(super) async fn recorded_bytes_of_checked_principal(
        &mut self,
        name: &str,
        work: &mut Budget,
    ) -> Result<Vec<u8>, StorageError> {
        // A failure that the transaction latched refuses the first query below.
        let result = async {
            self.recorded_identity(name, work).await?;
            // The name holds 40 or 64 bytes, as the identity check proved.
            work.charge_decoded(name.len() * 2 + 1024)?;
            self.read_chain(
                name,
                work,
                &mut crate::storage::content::SqlMeter::Unmetered,
            )
            .await
        }
        .await;
        self.record(result)
    }

    /// Find the row of a native name, without reading its content.
    ///
    /// The row may hold the full content or a delta. The proof checks every stored
    /// artifact through [`WriteTransaction::prove_content_storage`], and each read of
    /// content checks its own chain.
    /// # Arguments
    /// * `name` - Exact full canonical native name.
    /// * `work` - The operation ledger.
    /// # Returns
    /// Exact RID and receipt of a row that is not a phantom.
    /// # Errors
    /// Refuses a malformed name, a missing, phantom or malformed row and SQL failures.
    async fn recorded_identity(
        &mut self,
        name: &str,
        work: &mut Budget,
    ) -> Result<(i64, i64), StorageError> {
        native_name_grammar(name)?;
        // blob.uuid is unique, so the lookup reads one row in one statement.
        let rows=unique_row(self,"SELECT rid,rcvid FROM blob WHERE uuid=?1 AND typeof(rid)='integer' AND typeof(rcvid)='integer' AND size>=0",vec![Value::Text(name.into())],64,work).await?;
        content_identity(&rows)
    }

    /// Find the row of the version of a file that an F card names, or its tombstone.
    ///
    /// The row may hold the full content or a delta, as for
    /// [`Self::recorded_identity`]. When the file has no row, a row of `g_purged` that
    /// names the hash with the same path makes it a tombstone, which `gos v purge`
    /// left. Its RID and its receipt are 0.
    /// # Arguments
    /// * `name` - Exact full canonical native name.
    /// * `path` - The path of the F card.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The RID and the receipt of the row, or `(0, 0)` for a tombstone.
    /// # Errors
    /// Refuses a malformed name, a phantom or malformed row, a missing row whose
    /// hash no purge of the same path names, and SQL failures.
    async fn file_identity(
        &mut self,
        name: &str,
        path: &str,
        work: &mut Budget,
    ) -> Result<(i64, i64), StorageError> {
        native_name_grammar(name)?;
        let rows=unique_row(self,"SELECT rid,rcvid FROM blob WHERE uuid=?1 AND typeof(rid)='integer' AND typeof(rcvid)='integer' AND size>=0 UNION ALL SELECT 0,0 FROM g_purged WHERE artifact_hash=?1 AND path=?2 AND NOT EXISTS(SELECT 1 FROM blob WHERE uuid=?1)",vec![Value::Text(name.into()),Value::Text(path.into())],64,work).await?;
        match rows.as_slice() {
            [row] if row.as_slice() == [Value::Integer(0), Value::Integer(0)] => Ok((0, 0)),
            [] if bounded_scalar(
                self,
                "SELECT NOT EXISTS(SELECT 1 FROM blob WHERE uuid=?1)",
                vec![Value::Text(name.into())],
                work,
            )
            .await?
                != 0 =>
            {
                Err(StorageError::state(super::purge::missing_artifact(
                    name, path,
                )))
            }
            _ => content_identity(&rows),
        }
    }

    /// Say whether a check-in may hold a captured path, by [`may_hold_captures`] on its
    /// row of Fossil's table `private` and its value of the tag `branch`.
    /// # Arguments
    /// * `rid` - The RID of the check-in.
    /// * `work` - The operation ledger.
    /// # Returns
    /// True for a private check-in on the branch of a compartment.
    /// # Errors
    /// Refuses SQL failures and exhausted work.
    async fn holds_captures(&mut self, rid: i64, work: &mut Budget) -> Result<bool, StorageError> {
        // The query always gives one row. A check-in with no branch gives the empty name.
        let rows = bounded_rows(
            self,
            "SELECT EXISTS(SELECT 1 FROM private WHERE rid=?1),CAST(coalesce((SELECT x.value FROM tagxref x JOIN tag t ON t.tagid=x.tagid AND t.tagname='branch' WHERE x.rid=?1 AND x.tagtype>0),'') AS BLOB)",
            vec![Value::Integer(rid)],
            1,
            4096,
            work,
        )
        .await?;
        let message = "recording branch of a check-in";
        let row = rows.first().map_or(&[][..], Vec::as_slice);
        let [private, branch] = columns::<2>(row, message)?;
        let private = super::update::integer_value(private, message)? != 0;
        let branch = super::update::blob_value(branch, message)?;
        let branch = Some(branch.as_slice()).filter(|branch| !branch.is_empty());
        Ok(may_hold_captures(private, branch))
    }

    /// Read the F cards of a parsed manifest, with the row of each file.
    ///
    /// The method reads the identity of each file and no file content.
    /// # Arguments
    /// * `rid` - The RID of the manifest.
    /// * `artifact` - The parsed manifest.
    /// * `limits` - The path ceilings.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The files in the order of the manifest, and the receipt of each file.
    /// # Errors
    /// Refuses a path that is not a tracking path, a mode other than plain or
    /// executable, a renamed or deleted file, a missing file row and exhausted work. It
    /// refuses a captured path in a check-in for which [`may_hold_captures`] gives false. It
    /// refuses a symlink, mode `l`, as unsupported, because no command of Gossil
    /// writes or records one.
    pub(super) async fn manifest_files(
        &mut self,
        rid: i64,
        artifact: &crate::artifact::ParsedArtifact,
        limits: AdmissionLimits,
        work: &mut Budget,
    ) -> Result<(Vec<RecordedFile>, Vec<i64>), StorageError> {
        let n = limits.parser.entries;
        let width = limits.parser.input_bytes;
        let mut files = Vec::new();
        let mut receipts = Vec::new();
        let mut captures = None;
        for file in artifact.files() {
            let path = std::str::from_utf8(&file.name().bytes)
                .map_err(because("recording file path UTF-8"))?
                .to_owned();
            let bounds = super::tracking::TrackingLimits {
                paths: n,
                path_bytes: width,
                components: n,
                retained_bytes: limits.content.max_total_decoded_bytes,
                io_buffer_bytes: 4096,
            };
            // Only a check-in C of a compartment may hold a captured path, below
            // `.gossil/capture/`, which no working copy shows. Each other check-in
            // holds only tracking paths, as each check-in did before captures.
            if super::compartment_branch::captured(&path) && captures.is_none() {
                captures = Some(self.holds_captures(rid, work).await?);
            }
            if captures == Some(true) {
                super::tracking::capture::checked_name(&path, bounds)?;
            } else {
                super::tracking::capture::checked_path(&path, bounds)?;
            }
            let mode = file_mode(file.permissions(), &path)?;
            let name = std::str::from_utf8(
                file.hash()
                    .ok_or(StorageError::state("recording deleted file"))?,
            )
            .map_err(because("recording file hash UTF-8"))?
            .to_owned();
            // Only the identity of each file is read. Its bytes are checked when
            // stored, and by the proof of every stored artifact. A version that
            // `gos v purge` removed has RID 0 and receipt 0, as the `mlink` row of a
            // stock rebuild of a shunned hash has `fid` 0 (rule 3 of the proof of a
            // purged history).
            let (fid, file_receipt) = self.file_identity(&name, &path, work).await?;
            receipts.push(file_receipt);
            files.push(RecordedFile {
                path,
                hash: name,
                rid: fid,
                mode,
            });
        }
        Ok((files, receipts))
    }

    /// Read one check-in of a branch, or the shared root, with its files.
    ///
    /// It reads and parses the manifest, and the row of each file, and no file
    /// content. It keeps the parents of the P card, and checks nothing else, because the
    /// caller found the version on a branch.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `hash` - The full hash of the version.
    /// * `limits` - The content and parser ceilings.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// The identity, date, receipt, files and parents of the version.
    /// # Errors
    /// Refuses a missing or malformed manifest, a file that [`Self::manifest_files`]
    /// refuses, exhausted work and SQL failures.
    pub(super) async fn recorded_version(
        &mut self,
        principal: &Principal,
        hash: &str,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<RecordedCommit, StorageError> {
        let (rid, receipt, bytes) = self.recorded_content(principal, hash, work).await?;
        charge_manifest_retention(&bytes, work)?;
        let artifact = parse_owned_recording_budgeted(self, bytes, parse, work).await?;
        let (files, _) = self.manifest_files(rid, &artifact, limits, work).await?;
        Ok(RecordedCommit {
            rid,
            hash: hash.to_owned(),
            date: artifact
                .date_token()
                .ok_or(StorageError::state("recording date missing"))?
                .to_vec(),
            julian: artifact
                .date()
                .ok_or(StorageError::state("recording Julian date missing"))?,
            receipt,
            files,
            parents: manifest_parents(&artifact)?,
        })
    }

    /// Read a check-in that the walk names but does not hold, such as the parent of the
    /// first check-in of a branch or the merged check-in of a merge of stock Fossil,
    /// through a cache of one version.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `hash` - The hash of the check-in.
    /// * `root` - The shared root, which needs no read.
    /// * `cache` - The check-in that the walk read this way last.
    /// * `limits` - The content and parser ceilings.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// The check-in, with its files.
    /// # Errors
    /// The refusals of [`Self::recorded_version`].
    #[allow(
        clippy::too_many_arguments,
        reason = "one read of a version takes the ledgers of the walk and its cache"
    )]
    async fn included_version(
        &mut self,
        principal: &Principal,
        hash: &str,
        root: &RecordedCommit,
        cache: &mut Option<RecordedCommit>,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<RecordedCommit, StorageError> {
        if hash == root.hash {
            return Ok(root.clone());
        }
        if let Some(held) = cache.as_ref().filter(|held| held.hash == hash) {
            return Ok(held.clone());
        }
        let version = self
            .recorded_version(principal, hash, limits, work, parse)
            .await?;
        *cache = Some(version.clone());
        Ok(version)
    }

    /// Find the tip of `trunk`, the tip of each other branch and the forks.
    ///
    /// The tip of `trunk` is its newest open leaf by date other than the shared root. The root is a
    /// leaf until the first check-in of `trunk` follows it, as in Fossil, since no
    /// check-in of its branch follows it before. Each commit keeps the `leaf` table, as
    /// Fossil does, and the full proof checks it against the replay of the history.
    ///
    /// The tips are read by branch, from the `branch` tag of each leaf in `tagxref`. A
    /// branch name has at most one open leaf in each scope (rule 4 of the branch and tag
    /// amendment). A private leaf is the tip of a private branch, and a public leaf of a
    /// name other than `trunk` is the tip of a shared branch. A second open public leaf
    /// of a branch is a fork, as in Fossil, whoever wrote it. The tip is the newest open
    /// leaf by date, which Fossil's `update trunk` selects, and each other one goes to
    /// the forks, which the walk reads as side lines. It refuses a private leaf of `trunk`, a leaf of a `gossil-private/` name
    /// and a leaf with no branch, by name.
    /// # Arguments
    /// * `shared_rid` - The RID of the shared root.
    /// * `limits` - The ceilings of one value and of the count of leaves.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The hash of the tip of `trunk`, `None` before its first check-in, and the tip of
    /// each private and shared branch.
    /// # Errors
    /// Refuses a leaf with a child on its branch, two open leaves of one private branch, a leaf with no branch, a private
    /// leaf of `trunk`, a leaf of a `gossil-private/` name, a malformed hash and SQL
    /// failures.
    pub(super) async fn line_tips(
        &mut self,
        shared_rid: i64,
        limits: AdmissionLimits,
        work: &mut Budget,
    ) -> Result<Tips, StorageError> {
        const SHAPE: &str = "recording tip shape";
        // Each leaf of a private branch is one more row, so the count of leaves is
        // bounded as the count of paths of one checkout is.
        let rows = bounded_rows(
            self,
            "SELECT CAST(b.uuid AS BLOB),EXISTS(SELECT 1 FROM private p WHERE p.rid=l.rid),(SELECT CAST(x.value AS BLOB) FROM tagxref x JOIN tag t ON t.tagid=x.tagid AND t.tagname='branch' WHERE x.rid=l.rid AND x.tagtype>0),EXISTS(SELECT 1 FROM tagxref c WHERE c.rid=l.rid AND c.tagid=9 AND c.tagtype>0),l.rid FROM leaf l JOIN blob b ON b.rid=l.rid WHERE l.rid<>?1 ORDER BY (SELECT max(e.mtime) FROM event e WHERE e.objid=l.rid) DESC,l.rid",
            vec![Value::Integer(shared_rid)],
            limits.parser.entries.saturating_add(2),
            limits.parser.input_bytes,
            work,
        )
        .await?;
        let mut tips = Tips::default();
        let mut open = BTreeSet::new();
        for row in &rows {
            let [hash, flag, branch, closed, rid] = columns(row, SHAPE)?;
            let rid = super::update::integer_value(rid, SHAPE)?;
            let hash = text_value(hash, SHAPE)?;
            let branch = match branch {
                Value::Null => None,
                value => Some(text_value(value, SHAPE)?),
            };
            // Each flag is the value of EXISTS, 0 or 1.
            let is_private = matches!(flag, Value::Integer(1));
            let closed = matches!(closed, Value::Integer(1));
            // A private leaf of a branch other than `trunk` is the tip of a private
            // branch, and a public leaf of a branch other than `trunk` the tip of a
            // shared branch. No branch takes a `gossil-private/` name. Each name has at
            // most one open leaf in each scope (rule 4).
            if let Some(name) = branch.as_deref()
                && name != "trunk"
                && !name.starts_with("gossil-private/")
            {
                if !closed && !open.insert((name.to_owned(), is_private)) {
                    // A second open leaf of a shared branch is a fork, as in Fossil, which
                    // the walk reads as a side line, as on `trunk`. The tip is the newest
                    // open leaf by date, since the rows come newest first.
                    if !is_private {
                        tips.forks.push(hash);
                        continue;
                    }
                    // A compartment branch of a code branch follows the forks of its code
                    // branch, so it may have several open leaves (CBR-07). The walk reads
                    // each as a line that ends where it joins another.
                    if fork_of_notes(name) {
                        tips.branches.push(BranchTip {
                            rid,
                            hash,
                            name: name.to_owned(),
                            closed,
                            private: is_private,
                        });
                        continue;
                    }
                    let scope = "private";
                    return Err(StorageError::state(format!(
                        "recording {scope} branch {name:?} has two open leaves"
                    )));
                }
                tips.branches.push(BranchTip {
                    rid,
                    hash,
                    name: name.to_owned(),
                    closed,
                    private: is_private,
                });
                continue;
            }
            // A read leaves out a public leaf on a private name, which `verify` and each
            // write refuse.
            if self.lenient
                && !is_private
                && branch
                    .as_deref()
                    .is_some_and(|name| name.starts_with("gossil-private/"))
            {
                continue;
            }
            if is_private || branch.as_deref() != Some("trunk") {
                return Err(StorageError::state(other_branch(
                    &hash,
                    branch.as_deref(),
                    is_private,
                )));
            }
            if tips.shared.is_some() {
                // A second leaf of `trunk` is a fork, as in Fossil. The tip is the newest
                // leaf by date, and each other leaf is a side line of the walk.
                tips.forks.push(hash);
                continue;
            }
            tips.shared = Some(hash);
        }
        // A leaf has no child on its branch, as Fossil's `leaf_eval` decides. A stale row
        // of an older check-in could take the tip or pass for a fork, so check the rows
        // always.
        let stale = bounded_rows(
            self,
            STALE_LEAF,
            vec![Value::Integer(shared_rid)],
            1,
            limits.parser.input_bytes,
            work,
        )
        .await?;
        if let Some(row) = stale.first() {
            let [hash] = columns(row, SHAPE)?;
            let hash = text_value(hash, SHAPE)?;
            return Err(StorageError::state(format!(
                "the check-in {hash} is in the table leaf, though a check-in of its branch follows it, which only an edit of the file by hand does; restore a backup with gos v backup --repository REPO --restore BACKUP"
            )));
        }
        tips.any_branch = !tips.branches.is_empty();
        Ok(tips)
    }

    /// Give the branch of a public version: `trunk` for the root, and otherwise the
    /// branch of its `branch` tag.
    /// # Arguments
    /// * `root` - The shared root.
    /// * `version` - The public version.
    /// * `width` - The ceiling of one value.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The name of the branch.
    /// # Errors
    /// Refuses a version with no branch, and SQL failures.
    pub(super) async fn shared_branch_name(
        &mut self,
        root: &RecordedCommit,
        version: &RecordedCommit,
        width: usize,
        work: &mut Budget,
    ) -> Result<String, StorageError> {
        if version.hash == root.hash {
            return Ok("trunk".to_owned());
        }
        self.checkin_branch(version.rid, width, work)
            .await?
            .ok_or(StorageError::state("recording shared branch shape"))
    }

    /// Give the branch of a check-in, from its `branch` tag in `tagxref`.
    /// # Arguments
    /// * `rid` - The RID of the check-in.
    /// * `width` - The ceiling of one value.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The name of the branch, or `None` when the check-in has no `branch` tag.
    /// # Errors
    /// Refuses a malformed row and SQL failures.
    pub(super) async fn checkin_branch(
        &mut self,
        rid: i64,
        width: usize,
        work: &mut Budget,
    ) -> Result<Option<String>, StorageError> {
        const SHAPE: &str = "recording branch shape";
        let rows = bounded_rows(
            self,
            "SELECT CAST(value AS BLOB) FROM tagxref WHERE rid=?1 AND tagid=8 AND tagtype>0",
            vec![Value::Integer(rid)],
            1,
            width,
            work,
        )
        .await?;
        rows.first()
            .map(|row| {
                let [value] = columns(row, SHAPE)?;
                text_value(value, SHAPE)
            })
            .transpose()
    }

    /// Say whether the `private` table holds an artifact.
    /// # Arguments
    /// * `hash` - The full hash of the artifact.
    /// * `work` - The operation ledger.
    /// # Returns
    /// True when the artifact is private. An absent artifact is not private.
    /// # Errors
    /// Refuses SQL failures and exhausted work.
    pub(super) async fn artifact_is_private(
        &mut self,
        hash: &str,
        work: &mut Budget,
    ) -> Result<bool, StorageError> {
        Ok(bounded_scalar(
            self,
            "SELECT EXISTS(SELECT 1 FROM blob b JOIN private p ON p.rid=b.rid WHERE b.uuid=?1)",
            vec![Value::Text(hash.into())],
            work,
        )
        .await?
            != 0)
    }

    /// Read one check-in of a line, and keep its facts.
    ///
    /// The parse keeps the bytes of the manifest, with no copy, and the walk drops it
    /// once it has the facts, so a long comment is held once.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `hash` - The hash of the check-in.
    /// * `kind` - The line of the check-in: `trunk`, a private branch or a shared branch.
    /// * `check` - Read the row of each file, and check that the check-in is on its
    ///   branch: private on a private branch and public otherwise. A read takes the
    ///   flag from the `private` table, so only the proof and a write check it.
    /// * `cards` - Keep the U and C cards.
    /// * `limits` - The content and parser ceilings.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// The facts, and the length of the manifest when `check` is set.
    /// # Errors
    /// Refuses a manifest that is not SHA3-256, a malformed manifest or file, a
    /// check-in on the other line, exhausted work and SQL failures.
    #[allow(
        clippy::too_many_arguments,
        reason = "one read of a check-in takes its line, what to keep and the ledgers"
    )]
    async fn read_walked(
        &mut self,
        principal: &Principal,
        hash: String,
        kind: LineKind,
        check: bool,
        cards: bool,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<(WalkedCommit, Option<usize>), StorageError> {
        // A read takes the flag of each check-in from Fossil's `private` table, so that
        // after a stock `fossil publish` of the leaf of a private branch the walk still
        // shows each private check-in before it as private. The proof and each write
        // take the flag from the chain of commits, and refuse a check-in that the
        // table holds in the other scope.
        let private = if self.lenient {
            self.artifact_is_private(&hash, work).await?
        } else {
            kind == LineKind::Branch
        };
        let named = matches!(kind, LineKind::Branch | LineKind::SharedBranch);
        let (rid, receipt, bytes) = self.recorded_content(principal, &hash, work).await?;
        if hash.len() != 64 {
            return Err(StorageError::state("recording manifest hash policy"));
        }
        charge_manifest_retention(&bytes, work)?;
        // A check needs only the length of the manifest after the parse.
        let length = check.then_some(bytes.len());
        let artifact = parse_owned_recording_budgeted(self, bytes, parse, work).await?;
        let parents = manifest_parents(&artifact)?;
        // A timeline prints no file, so it reads no file row.
        let (files, receipts) = if check {
            self.manifest_files(rid, &artifact, limits, work).await?
        } else {
            (Vec::new(), Vec::new())
        };
        // Rule 6 of the proof of a purged history: no public check-in names a purged
        // hash, until a purge of a shared branch adds a public tombstone.
        if !private && let Some(file) = files.iter().find(|file| file.rid == 0) {
            return Err(StorageError::state(super::purge::public_tombstone(
                &hash, &file.path, &file.hash,
            )));
        }
        let date = artifact
            .date_token()
            .ok_or(StorageError::state("recording date missing"))?
            .to_vec();
        let julian = artifact
            .date()
            .ok_or(StorageError::state("recording Julian date missing"))?;
        // The walk checks each public check-in by the rules of Fossil, whoever wrote it.
        // A read also takes a private check-in that the private ledger lacks as one of
        // stock Fossil, which `gos v verify` refuses, so that the read goes on.
        let fossil_rules = !private
            || (self.lenient
                && bounded_scalar(
                    self,
                    "SELECT NOT EXISTS(SELECT 1 FROM g_private_ledger WHERE rid=?1)",
                    vec![Value::Integer(rid)],
                    work,
                )
                .await?
                    != 0);
        // Only a check-in of stock Fossil renames a file. The canonical manifest that
        // the walk rebuilds for a check-in of Gossil has no prior name.
        let renames: Vec<(String, String)> = artifact
            .files()
            .iter()
            .filter_map(|file| {
                let prior = file.prior_name()?;
                Some((
                    String::from_utf8_lossy(&file.name().bytes).into_owned(),
                    String::from_utf8_lossy(&prior.bytes).into_owned(),
                ))
            })
            .collect();
        let mut cherrypicks = Vec::new();
        for pick in artifact.cherrypicks() {
            let target = pick.target();
            let exclude = target.first() == Some(&b'-');
            // The parser admits a Q card only with a `+` or `-` before the hash.
            let target = target.get(1..).unwrap_or_default();
            let target = String::from_utf8_lossy(target).into_owned();
            // A public Q card that names a private check-in would send its hash. A write
            // and `verify` refused it in `refuse_exposed` before the walk, so only a
            // read, which does not run that rule, refuses it here.
            if self.lenient && !private && self.artifact_is_private(&target, work).await? {
                return Err(StorageError::state(format!(
                    "{} names the private check-in {target} in a cherry-pick Q card, so a push from this file would send that hash. {EXPOSED_RECOVERY}",
                    foreign_subject(&artifact, &hash)
                )));
            }
            cherrypicks.push((target, exclude));
        }
        if fossil_rules {
            // A read shows a check-in of stock Fossil with a card that the proof does
            // not replay. The full manifest of a B card is not the card list, so even a
            // read refuses it.
            if let Err(error) = check_foreign_manifest(&artifact, &hash)
                && (!self.lenient || artifact.baseline().is_some())
            {
                return Err(error);
            }
        }
        let start = named.then(|| branch_cards(&artifact)).flatten();
        let close = named && closes(&artifact);
        let tags = plain_tags(&artifact);
        let code = code_cards(&artifact);
        // The cards leave the artifact with no copy, and the rest of it is freed.
        let (user, comment) = if cards {
            let (user, comment) = artifact.into_user_and_comment();
            (user.map(|card| card.bytes), comment.map(|card| card.bytes))
        } else {
            (None, None)
        };
        ensure(
            !check || self.artifact_is_private(&hash, work).await? == private,
            EXACT_PARENTS,
        )?;
        Ok((
            WalkedCommit {
                commit: RecordedCommit {
                    rid,
                    hash,
                    date,
                    julian,
                    receipt,
                    files,
                    parents,
                },
                private,
                branch: named,
                start,
                close,
                tags,
                code,
                user,
                comment,
                receipts,
                fossil_rules,
                renames,
                cherrypicks,
            },
            length,
        ))
    }

    /// Walk the chain of commits of each branch from its tip back to the shared root.
    ///
    /// The walk reads and parses the shared root and the check-ins that `reach`
    /// names. A check-in of `trunk` names the one before it, or the root. The first
    /// check-in of any other branch names the check-in that the branch starts from,
    /// and each later one the check-in before it on its branch. The walk refuses a
    /// history as soon as it reads more check-ins that Gossil wrote than the sum of the generations of all checkouts, closed ones included. A
    /// stock check-in does not count.
    ///
    /// With [`Reach::Proof`] and [`Reach::Manifests`] the walk gives the check-ins of
    /// every branch newest first by date, each once. With [`Reach::Manifests`] it stops
    /// after its count of check-ins. With [`Reach::Parent`] it reads only the tip of each
    /// branch and their parents. When a walk reaches the root on each branch, it checks
    /// that the checkout is at one of the check-ins that it read, or at the root.
    ///
    /// When each manifest is full or a delta of the next newer one, a page and a
    /// commit each cost what they read, and not the length of the history. A manifest
    /// that is a delta at the end of a long chain costs one step for each link, as in
    /// Fossil.
    ///
    /// For each check-in, the walk keeps its identity, date, receipt, files, parents,
    /// user and comment. It drops each manifest and its parse once it has them, and
    /// keeps only the length of the manifest.
    ///
    /// With [`Reach::Proof`] the walk checks each
    /// check-in against its parents through [`check_recorded_commit`] as soon as it has
    /// read them, then replays it through [`WriteTransaction::replay_checkin`], and drops
    /// it unless it is the tip of its branch. It reads the second parent of a stock
    /// merge again, through a cache of one check-in. So the proof holds one manifest at a
    /// time, the files of at most six check-ins, and a few facts of each other
    /// check-in. With [`Reach::Parent`] the walk checks each tip against its parents.
    /// With [`Reach::Manifests`] it keeps only the hash of each check-in that the page
    /// skips, and checks no check-in against its parents.
    ///
    /// The proof also checks that the receive records of the private check-ins rise in
    /// the order of the walk. Fossil's rules check each public check-in, which a push of
    /// stock Fossil may bring under one record with others.
    ///
    /// The walk reads the identity of each file of a check-in that it checks, and no
    /// file content. The proof reads every stored artifact once, before the walk,
    /// through [`WriteTransaction::prove_content_storage`]. The walk reads a manifest
    /// stored as a delta through its chain, and the cache of `work` keeps each
    /// manifest that the walk read, so the next older one applies one delta.
    /// # Arguments
    /// * `principal` - Owner authenticated by the enclosing catalog 25 admission.
    /// * `shared_hash` - Immutable empty public S authenticated by that admission.
    /// * `limits` - Content/parser ceilings.
    /// * `work` - Caller-owned content/SQL/hash allowance.
    /// * `parse` - Caller-owned parser compartments.
    /// * `reach` - How much of the history to read.
    /// * `selected` - The checkout of the command, or `None` for the full proof, which
    ///   checks the version of every checkout.
    /// # Returns
    /// The walk gives these values:
    /// - the shared root and the checkout facts
    /// - the facts of each check-in kept, oldest first
    /// - the count of check-ins read, and the replay of the proof
    /// - the count of newest check-ins skipped, and whether the walk reached the shared root
    /// # Errors
    /// Rejects a malformed manifest or parent, a cycle, more check-ins than the
    /// generation, a check-in that [`check_recorded_commit`] refuses, receipts out of
    /// order, exhausted bounds and SQL failures.
    #[expect(
        clippy::too_many_arguments,
        reason = "the walk takes the checkout of the command beside the ledgers of the proof"
    )]
    pub(super) async fn walk_recorded_history(
        &mut self,
        principal: &Principal,
        shared_hash: &str,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut ParseWork,
        reach: Reach,
        selected: Option<&str>,
    ) -> Result<Walk, StorageError> {
        self.walk_recorded_lines(
            principal,
            shared_hash,
            limits,
            (work, parse),
            reach,
            selected,
            Lines::All,
        )
        .await
    }

    /// Read the shared root: the empty check-in that each chain of commits starts from.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `shared_hash` - The hash of the shared root.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// The root, with no file and no parent, and the bytes of its U and C cards.
    /// # Errors
    /// Refuses a root that is not the empty check-in, and the refusals of the read.
    pub(super) async fn read_shared_root(
        &mut self,
        principal: &Principal,
        shared_hash: &str,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<(RecordedCommit, (Option<Vec<u8>>, Option<Vec<u8>>)), StorageError> {
        let (srid, sreceipt, sbytes) = self.recorded_content(principal, shared_hash, work).await?;
        charge_manifest_retention(&sbytes, work)?;
        let root = parse_recording_budgeted(self, &sbytes, parse, work).await?;
        require_empty_shared_root(&root)?;
        let shared_cards = (
            root.user().map(|card| card.bytes.clone()),
            root.comment().map(|card| card.bytes.clone()),
        );
        let shared = RecordedCommit {
            rid: srid,
            hash: shared_hash.into(),
            date: root
                .date_token()
                .ok_or(StorageError::state("recording root date"))?
                .to_vec(),
            julian: root
                .date()
                .ok_or(StorageError::state("recording root Julian date"))?,
            receipt: sreceipt,
            files: vec![],
            parents: vec![],
        };
        Ok((shared, shared_cards))
    }

    /// Walk the lines of the history that `lines` selects, as
    /// [`Self::walk_recorded_history`] walks them all.
    ///
    /// [`Lines::Code`] leaves out the branch of each compartment. [`Lines::Branch`] reads
    /// only one branch, with no side line, and does not check that the head of the working
    /// copy is on it, since a C is never a head. Both skip the check that a complete walk
    /// read a check-in, since a part of the history can be empty.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `shared_hash` - The shared root.
    /// * `limits` - Content/parser ceilings.
    /// * `ledgers` - The operation and parser ledgers.
    /// * `reach` - How much of the history to read.
    /// * `selected` - The checkout of the command, or `None` for the full proof.
    /// * `lines` - The lines to read.
    /// # Returns
    /// The walk, as [`Self::walk_recorded_history`] gives it.
    /// # Errors
    /// The refusals of [`Self::walk_recorded_history`].
    #[expect(
        clippy::too_many_arguments,
        reason = "the walk takes the checkout of the command and its lines beside the ledgers"
    )]
    pub(super) async fn walk_recorded_lines(
        &mut self,
        principal: &Principal,
        shared_hash: &str,
        limits: AdmissionLimits,
        ledgers: (&mut Budget, &mut ParseWork),
        reach: Reach,
        selected: Option<&str>,
        lines: Lines,
    ) -> Result<Walk, StorageError> {
        let (work, parse) = ledgers;
        let width = limits.parser.input_bytes;
        let (shared, shared_cards) = self
            .read_shared_root(principal, shared_hash, work, parse)
            .await?;
        // The working copy is at its one head. `None` names the root.
        let count = self.checkout_inventory().await?;
        let checkouts = bounded_rows(
            self,
            "SELECT checkout_id,CASE WHEN head IS NOT ?1 THEN head END,generation,pending_version FROM g_checkout ORDER BY checkout_id",
            vec![Value::Text(shared_hash.into())],
            count,
            width,
            work,
        )
        .await?;
        let mut facts = Vec::with_capacity(checkouts.len());
        let mut bound = bounded_scalar(
            self,
            "SELECT closed_generation FROM g_storage WHERE singleton=1",
            vec![],
            work,
        )
        .await?;
        for row in &checkouts {
            // Admission checked the shape of each row, so these refusals guard a
            // changed database.
            let one = checkout_facts(std::slice::from_ref(row))?;
            bound = bound
                .checked_add(*one.generation)
                .ok_or(StorageError::state(MISMATCH))?;
            facts.push((
                one.checkout_id.clone(),
                one.cursor,
                *one.generation,
                *one.pending,
            ));
        }
        let index = match selected {
            Some(id) => facts.iter().position(|fact| fact.0 == id),
            None => (!facts.is_empty()).then_some(0),
        }
        .ok_or(StorageError::state("recording checkout unavailable"))?;
        let currents = match selected {
            Some(_) => vec![facts[index].1.clone()],
            None => facts.iter().map(|fact| fact.1.clone()).collect(),
        };
        // The full proof selects the first checkout by ID, and checks each checkout
        // after the walk.
        let (_, current, generation, pending) = facts.swap_remove(index);
        // The walk starts at the tips, and not at the version that the checkout is at,
        // which an update can move to an older version.
        self.lenient = !self.writes() && reach != Reach::Proof;
        let mut tips = self.line_tips(shared.rid, limits, work).await?;
        let mut currents = currents;
        match &lines {
            Lines::All => {}
            Lines::Code => tips
                .branches
                .retain(|tip| !super::compartment_branch::reserved(&tip.name)),
            Lines::Branch(name) => {
                tips.shared = None;
                tips.forks.clear();
                tips.branches.retain(|tip| tip.name == *name);
                // A C is never the head of a working copy.
                currents.clear();
            }
        }
        let mut walk = Walk {
            shared,
            shared_cards,
            current,
            generation,
            pending,
            bound,
            currents,
            branch_tips: tips.branches.clone(),
            forks: tips.forks.clone(),
            commits: Vec::new(),
            read: 0,
            replay: None,
            skipped: 0,
            complete: false,
            lines,
        };
        if reach == Reach::Parent {
            self.walk_tips(principal, &mut walk, tips, limits, work, parse)
                .await?;
        } else {
            self.walk_lines(principal, &mut walk, tips, reach, limits, work, parse)
                .await?;
        }
        // A part of the history can be empty, so only a walk of every line must read a
        // check-in.
        walk_fits_counters(
            (walk.complete && walk.lines == Lines::All, walk.read),
            (bound, pending, generation),
            reach != Reach::Parent,
        )?;
        Ok(walk)
    }

    /// Read the tip of `trunk` and its parent, and check the tip against its parent,
    /// for a commit or an update.
    ///
    /// It reads no check-in of another branch. A command that builds on one reads
    /// it and its parents through [`Self::branch_checkin`].
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `walk` - The walk, which takes the tips, oldest first.
    /// * `tips` - The tips of the lines.
    /// * `limits` - The content and parser ceilings.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// Success after each check.
    /// # Errors
    /// Refuses more check-ins than the generation, and each refusal of
    /// [`check_recorded_commit`].
    async fn walk_tips(
        &mut self,
        principal: &Principal,
        walk: &mut Walk,
        tips: Tips,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<(), StorageError> {
        let width = limits.parser.input_bytes;
        let shared_tip = tips.shared;
        let mut seen = BTreeSet::new();
        // A history with a branch other than `trunk`, or with a fork, has more check-ins
        // than the tips and their parents.
        let mut complete = !tips.any_branch && tips.forks.is_empty();
        let root_hash = walk.shared.hash.clone();
        let counted = |hash: &str, seen: &mut BTreeSet<String>| first_visit(seen, hash, &root_hash);
        // Only the private check-ins that Gossil wrote count against the bound of the
        // generations. A public check-in, of any writer, adds none.
        let generation = walk.bound;
        let mut own = 0_u64;
        let mut tally = |walked: &WalkedCommit| {
            own += u64::from(!walked.fossil_rules);
            if own > generation as u64 {
                return Err(StorageError::state(MISMATCH));
            }
            Ok(())
        };
        if let Some(hash) = shared_tip {
            counted(&hash, &mut seen)?;
            let (tip, length) = self
                .read_walked(
                    principal,
                    hash,
                    LineKind::Shared,
                    true,
                    true,
                    limits,
                    work,
                    parse,
                )
                .await?;
            tally(&tip)?;
            let parent = tip
                .commit
                .parents
                .first()
                .ok_or(StorageError::state(EXACT_PARENTS))?
                .clone();
            if !tip.fossil_rules {
                shared_parent(&tip.commit.parents)?;
            }
            let parent = if parent == walk.shared.hash {
                walk.shared.clone()
            } else {
                counted(&parent, &mut seen)?;
                let (parent, _) = self
                    .read_walked(
                        principal,
                        parent.clone(),
                        LineKind::Shared,
                        true,
                        false,
                        limits,
                        work,
                        parse,
                    )
                    .await?;
                tally(&parent)?;
                complete &=
                    matches!(parent.commit.parents.as_slice(), [root] if *root == walk.shared.hash);
                parent.commit
            };
            check_recorded_commit(
                (&tip, length.unwrap_or_default()),
                Parents {
                    root: &walk.shared,
                    primary: &parent,
                    included: None,
                    private: false,
                    branch: None,
                },
                work,
                width,
            )?;
            walk.commits.push(tip);
        }
        walk.read = seen.len();
        walk.complete = complete;
        // The version that the checkout is at must be a check-in of the history.
        walk.currents
            .iter()
            .try_for_each(|current| current_on_line(complete, current.as_ref(), &seen))
    }

    /// Read a check-in of a branch, a W of a private branch or an S of a shared branch
    /// other than `trunk`, and its parents, and check it against them as the full proof
    /// does, for a commit or an update that builds on it.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `walk` - The walk of the tips.
    /// * `hash` - The hash of the check-in.
    /// * `name` - The name of its branch.
    /// * `limits` - The content and parser ceilings.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// The check-in, with its files and parents.
    /// # Errors
    /// Refuses a check-in that the proof would refuse, and the refusals of the reads.
    #[allow(
        clippy::too_many_arguments,
        reason = "one check of a W takes its walk, its name and the ledgers"
    )]
    pub(super) async fn branch_checkin(
        &mut self,
        principal: &Principal,
        walk: &Walk,
        hash: &str,
        name: &str,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<RecordedCommit, StorageError> {
        let width = limits.parser.input_bytes;
        let kind = if self.artifact_is_private(hash, work).await? {
            LineKind::Branch
        } else {
            LineKind::SharedBranch
        };
        let (walked, length) = self
            .read_walked(
                principal,
                hash.to_owned(),
                kind,
                true,
                true,
                limits,
                work,
                parse,
            )
            .await?;
        let first = walked
            .commit
            .parents
            .first()
            .ok_or(StorageError::state(EXACT_PARENTS))?
            .clone();
        let parent = if first == walk.shared.hash {
            walk.shared.clone()
        } else {
            // The proof reads the parent through `read_walked`, which refuses a name
            // that is not SHA3-256, so a command that builds on the branch refuses it
            // too.
            if first.len() != 64 {
                return Err(StorageError::state("recording manifest hash policy"));
            }
            self.recorded_version(principal, &first, limits, work, parse)
                .await?
        };
        let facts = self
            .branch_facts((&walked, name), &parent, &walk.shared, width, work)
            .await?;
        let parents = Parents {
            root: &walk.shared,
            primary: &parent,
            included: None,
            private: walked.private,
            branch: Some(BranchParent {
                name,
                cancel: facts.cancel.as_deref(),
                start: walked.start.is_some(),
                origin: (0, 0.0),
                close: walked.close,
                extra: &facts.extra,
            }),
        };
        check_recorded_commit((&walked, length.unwrap_or_default()), parents, work, width)?;
        Ok(walked.commit)
    }

    /// Check the facts of a W that its manifest does not show alone, and give what its
    /// check needs.
    ///
    /// A W names exactly one parent. The first parent of a later W is a W of its
    /// branch. The first W of a branch follows any check-in: the root, an S or a W of
    /// another branch, and cancels the branch of that parent.
    /// # Arguments
    /// * `held` - The W and the name of its branch.
    /// * `parent` - Its parent.
    /// * `root` - The shared root.
    /// * `width` - The ceiling of one value.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The cancel of a first W.
    /// # Errors
    /// Refuses each fact that differs, and the refusals of the reads.
    async fn branch_facts(
        &mut self,
        held: (&WalkedCommit, &str),
        parent: &RecordedCommit,
        root: &RecordedCommit,
        width: usize,
        work: &mut Budget,
    ) -> Result<BranchFacts, StorageError> {
        const SHAPE: &str = "recording private branch shape";
        let (walked, name) = held;
        let parent_public =
            parent.hash == root.hash || !self.artifact_is_private(&parent.hash, work).await?;
        if !walked.private {
            return self
                .shared_branch_facts(walked, name, parent, (root, parent_public), width, work)
                .await;
        }
        ensure(walked.commit.parents.len() == 1, SHAPE)?;
        let parent_branch = if parent.hash == root.hash {
            Some("trunk".to_owned())
        } else {
            self.checkin_branch(parent.rid, width, work).await?
        };
        let cancel = match &walked.start {
            // The first W of a branch takes a new name, and cancels the branch of its
            // parent.
            Some(cards) => {
                let old = parent_branch.unwrap_or_default();
                let named = cards.name == name
                    && cards.name != old
                    && cards.cancel.as_deref() == Some(old.as_str())
                    && cards.cancels.len() == 1
                    && !name.starts_with("gossil-private/")
                    && name != "trunk";
                ensure(named, SHAPE)?;
                // The first C of a branch of a compartment follows the shared root or a C of
                // the compartment (rule P3), which `c_facts` checks. No other branch starts
                // from a C.
                if super::compartment_branch::reserved(name) {
                    let id = super::compartment_branch::compartment_id(name)
                        .ok_or(StorageError::state(COMPARTMENT_NAME))?;
                    ensure(self.native_compartment(id, work).await?, COMPARTMENT_NAME)?;
                } else {
                    ensure(
                        !super::compartment_branch::reserved(&old),
                        COMPARTMENT_START,
                    )?;
                }
                Some(old)
            }
            // A later W follows a W of its branch.
            None => {
                let follows = !parent_public && parent_branch.as_deref() == Some(name);
                ensure(follows, SHAPE)?;
                None
            }
        };
        // Each check-in C holds one code card, and no other check-in holds one (P1).
        match super::compartment_branch::compartment_id(name) {
            Some(id) if super::compartment_branch::reserved(name) => {
                self.c_facts(walked, name, id, parent, root, work).await?;
            }
            _ => ensure(
                walked.code.is_empty(),
                "recording code card: only a check-in C of a compartment holds a code card (rule P1 of the compartment branches)",
            )?,
        }
        Ok(BranchFacts {
            cancel,
            extra: Vec::new(),
        })
    }

    /// Check the rules P1 to P5 of the compartment branches amendment for one check-in C.
    ///
    /// P1: the C holds exactly one code card, and its row of `g_code_card` matches it. A
    /// `gossil-code` card names a code check-in that the SQLite file holds, which is no C
    /// and is dated no later than the C, and a `gossil-git` card names 40 or 64 lowercase
    /// hex digits. P2: a C with a `gossil-code` card is on a branch
    /// `gossil-compartment/ID/NAME`, and a C with a `gossil-git` card on
    /// `gossil-compartment/ID`. P3: the parent is the root or a C of the compartment with a
    /// card of the same kind. P4: the C that name one code check-in X form one chain. P5:
    /// the first C that names X follows the last C, written before it, that names the
    /// nearest first-parent ancestor of X that such a C names, or the root.
    /// # Arguments
    /// * `walked` - The C.
    /// * `name` - Its branch.
    /// * `id` - The registry ID of its compartment.
    /// * `parent` - Its parent.
    /// * `root` - The shared root.
    /// * `work` - The operation ledger.
    /// # Returns
    /// Success when each rule holds.
    /// # Errors
    /// Refuses the first rule that fails, and names the rule and the C.
    async fn c_facts(
        &mut self,
        walked: &WalkedCommit,
        name: &str,
        id: &str,
        parent: &RecordedCommit,
        root: &RecordedCommit,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        use super::recording_manifest::CardKind;
        let commit = &walked.commit;
        let refuse = |rule: &str, what: String| {
            Err(StorageError::state(format!(
                "the check-in C {} on the branch {name} breaks rule {rule} of the compartment branches: {what}",
                commit.hash
            )))
        };
        let [(kind, code)] = walked.code.as_slice() else {
            return refuse(
                "P1",
                format!(
                    "it holds {} code cards, and a check-in C holds exactly one",
                    walked.code.len()
                ),
            );
        };
        let canonical = matches!(code.len(), 40 | 64)
            && code
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if !canonical {
            return refuse(
                "P1",
                format!("its code card names {code:?}, which is not 40 or 64 lowercase hex digits"),
            );
        }
        let row = self.code_card(commit.rid, work).await?;
        if row.as_ref() != Some(&(id.to_owned(), *kind, code.clone())) {
            return Err(StorageError::state(format!(
                "the row of g_code_card of the check-in C {} differs from its code card; restore a backup with gos v backup --repository REPO --restore BACKUP",
                commit.hash
            )));
        }
        let prefix = format!("{}{id}", super::compartment_branch::PREFIX);
        let on_branch = match kind {
            CardKind::Code => {
                name.len() > prefix.len() + 1 && name.starts_with(&format!("{prefix}/"))
            }
            CardKind::Git => name == prefix,
        };
        if !on_branch {
            return refuse(
                "P2",
                format!(
                    "a C with a {} card is not on such a branch of its compartment",
                    kind.tag()
                ),
            );
        }
        if parent.hash != root.hash {
            let held = self.code_card(parent.rid, work).await?;
            if !held
                .is_some_and(|(parent_id, parent_kind, _)| parent_id == id && parent_kind == *kind)
            {
                return refuse(
                    "P3",
                    format!(
                        "its parent {} is neither the root nor a C of the compartment with a card of the same kind",
                        parent.hash
                    ),
                );
            }
        }
        if *kind == CardKind::Git {
            return Ok(());
        }
        let rows = bounded_rows(
            self,
            "SELECT b.rid,e.mtime FROM blob b JOIN event e ON e.objid=b.rid AND e.type='ci' WHERE b.uuid=?1",
            vec![Value::Text(code.clone())],
            1,
            256,
            work,
        )
        .await?;
        let Some([Value::Integer(x), Value::Real(x_date)]) = rows.first().map(Vec::as_slice) else {
            return refuse(
                "P1",
                format!(
                    "its code card names {code}, which is no check-in that the SQLite file holds"
                ),
            );
        };
        let x = *x;
        if self.code_card(x, work).await?.is_some() {
            return refuse("P1", format!("its code card names the check-in C {code}"));
        }
        if *x_date > commit.julian + 1e-8 {
            return refuse(
                "P1",
                format!("its code card names {code}, which is dated after the C"),
            );
        }
        let (rule, expected) = match self.newest_c_naming(id, code, commit.rid, work).await? {
            Some((_, previous)) => ("P4", Some(previous)),
            None => {
                let rows = bounded_rows(
                    self,
                    "SELECT p.pid,b.uuid FROM plink p JOIN blob b ON b.rid=p.pid WHERE p.cid=?1 AND p.isprim=1",
                    vec![Value::Integer(x)],
                    1,
                    256,
                    work,
                )
                .await?;
                let ancestor = match rows.first().map(Vec::as_slice) {
                    Some([Value::Integer(rid), Value::Text(hash)]) => Some((*rid, hash.clone())),
                    _ => None,
                };
                let found = match ancestor {
                    Some((rid, hash)) => self.paired_c(id, (rid, &hash), commit.rid, work).await?,
                    None => None,
                };
                ("P5", found.map(|(_, hash)| hash))
            }
        };
        let wanted = expected.unwrap_or_else(|| root.hash.clone());
        if parent.hash != wanted {
            return refuse(
                rule,
                format!("it follows {}, and it must follow {wanted}", parent.hash),
            );
        }
        Ok(())
    }

    /// Check the facts of an S of a shared branch other than `trunk` that its manifest
    /// does not show alone.
    ///
    /// An S of a shared branch names one public parent. The first S of a branch follows
    /// an S of any shared branch, or the root, and cancels its branch, as
    /// `fossil commit --branch` and `fossil branch new` do. A later S follows an S of its
    /// branch.
    /// # Arguments
    /// * `walked` - The S.
    /// * `name` - The name of its branch.
    /// * `parent` - Its parent.
    /// * `shared` - The shared root, and whether the parent is public.
    /// * `width` - The ceiling of one value.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The cancel of a first S.
    /// # Errors
    /// Refuses each fact that differs, and SQL failures.
    async fn shared_branch_facts(
        &mut self,
        walked: &WalkedCommit,
        name: &str,
        parent: &RecordedCommit,
        shared: (&RecordedCommit, bool),
        width: usize,
        work: &mut Budget,
    ) -> Result<BranchFacts, StorageError> {
        const SHAPE: &str = "recording shared branch shape";
        let (root, parent_public) = shared;
        let parents = walked.commit.parents.len();
        let shape = (parents == 1 || (walked.fossil_rules && parents == 2)) && parent_public;
        ensure(shape, SHAPE)?;
        let parent_branch = if parent.hash == root.hash {
            Some("trunk".to_owned())
        } else {
            self.checkin_branch(parent.rid, width, work).await?
        };
        let mut extra = Vec::new();
        let cancel = match &walked.start {
            Some(cards) => {
                let old = parent_branch.unwrap_or_default();
                // Stock `fossil branch new` also cancels each other propagating tag
                // of its basis, in the order of the names.
                let cancelled = if walked.fossil_rules {
                    cards.cancels.contains(&old)
                } else {
                    cards.cancel.as_deref() == Some(old.as_str()) && cards.cancels.len() == 1
                };
                let named = cards.name == name
                    && cards.name != old
                    && cancelled
                    && !name.starts_with("gossil-private/")
                    && !super::compartment_branch::reserved(name)
                    && !super::compartment_branch::reserved(&old)
                    && name != "trunk";
                ensure(named, SHAPE)?;
                extra = cards
                    .cancels
                    .iter()
                    .filter(|tag| **tag != old)
                    .cloned()
                    .collect();
                Some(old)
            }
            None => {
                ensure(parent_branch.as_deref() == Some(name), SHAPE)?;
                None
            }
        };
        Ok(BranchFacts { cancel, extra })
    }

    /// Say whether a hash names a check-in W of a private branch.
    ///
    /// A check-in C of the branch of a compartment is such a W.
    /// # Arguments
    /// * `hash` - The full hash.
    /// * `work` - The operation ledger.
    /// # Returns
    /// True for a private check-in whose branch is not `trunk` and has no
    /// `gossil-private/` name.
    /// # Errors
    /// Refuses SQL failures.
    pub(super) async fn names_w(
        &mut self,
        hash: &str,
        work: &mut Budget,
    ) -> Result<bool, StorageError> {
        Ok(bounded_scalar(
            self,
            "SELECT EXISTS(SELECT 1 FROM blob b JOIN private p ON p.rid=b.rid JOIN tagxref x ON x.rid=b.rid AND x.tagid=8 AND x.tagtype>0 WHERE b.uuid=?1 AND x.value NOT GLOB 'gossil-private/*' AND x.value<>'trunk')",
            vec![Value::Text(hash.into())],
            work,
        )
        .await?
            != 0)
    }

    /// Say whether a hash names a public check-in of a shared branch other than `trunk`.
    /// # Arguments
    /// * `hash` - The full hash.
    /// * `work` - The operation ledger.
    /// # Returns
    /// True for a public check-in whose branch is not `trunk` and has no
    /// `gossil-private/` name.
    /// # Errors
    /// Refuses SQL failures.
    pub(super) async fn names_shared_branch(
        &mut self,
        hash: &str,
        work: &mut Budget,
    ) -> Result<bool, StorageError> {
        Ok(bounded_scalar(
            self,
            "SELECT EXISTS(SELECT 1 FROM blob b JOIN tagxref x ON x.rid=b.rid AND x.tagid=8 AND x.tagtype>0 WHERE b.uuid=?1 AND NOT EXISTS(SELECT 1 FROM private p WHERE p.rid=b.rid) AND x.value<>'trunk' AND x.value NOT GLOB 'gossil-private/*')",
            vec![Value::Text(hash.into())],
            work,
        )
        .await?
            != 0)
    }

    /// Walk every line newest first, for a page of the timeline or the full proof.
    ///
    /// The lines are `trunk`, one line for each leaf of another branch, from the leaf
    /// back to the first check-in of its branch, and the side lines of stock Fossil.
    /// The walk holds the next check-in of each line, and gives the newest one, so it
    /// gives each check-in once. It reads the next check-in of a line only when it
    /// needs it, so a page of a history of one line reads only its count.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `walk` - The walk, which takes the kept check-ins, oldest first.
    /// * `tips` - The tips of the lines.
    /// * `reach` - [`Reach::Manifests`] or [`Reach::Proof`].
    /// * `limits` - The content and parser ceilings.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// Success after the walk.
    /// # Errors
    /// The refusals of [`Self::walk_recorded_history`].
    #[allow(
        clippy::too_many_arguments,
        reason = "the walk takes the tips, its reach and the ledgers"
    )]
    #[allow(
        clippy::too_many_lines,
        reason = "one loop gives the check-ins of every line in order and checks each"
    )]
    async fn walk_lines(
        &mut self,
        principal: &Principal,
        walk: &mut Walk,
        tips: Tips,
        reach: Reach,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<(), StorageError> {
        let width = limits.parser.input_bytes;
        let (skip, stop, proof) = match reach {
            Reach::Manifests(skip, count) => (skip, count, false),
            Reach::Proof | Reach::Parent => (0, usize::MAX, true),
        };
        let root = walk.shared.clone();
        // Line 0 is `trunk`, and each later line a branch from one of its leaves.
        let mut lines = vec![WalkLine::new(LineKind::Shared, tips.shared, None)];
        for tip in tips.branches {
            let kind = if tip.private {
                LineKind::Branch
            } else {
                LineKind::SharedBranch
            };
            let mut line = WalkLine::new(kind, Some(tip.hash.clone()), Some(tip.name));
            if proof {
                line.origin = self.branch_origin(&tip.hash, width, work).await?;
            }
            lines.push(line);
        }
        // Each side line of stock Fossil: a fork of `trunk`, or the side of a merge. The
        // branch of one compartment has none.
        let ends: Vec<String> = lines
            .iter()
            .filter_map(|line| line.cursor.clone())
            .collect();
        let sides = if matches!(walk.lines, Lines::Branch(_)) {
            Vec::new()
        } else {
            self.side_lines(&ends, &tips.forks, &root, limits, work)
                .await?
        };
        for (head, stop, leaf) in sides {
            // A side line of a shared branch other than `trunk` takes the tag rows of
            // that branch, as its other line does.
            let rid = bounded_scalar(
                self,
                "SELECT rid FROM blob WHERE uuid=?1",
                vec![Value::Text(head.clone())],
                work,
            )
            .await?;
            let name = self
                .checkin_branch(rid, width, work)
                .await?
                .filter(|name| name != "trunk");
            let kind = if name.is_some() {
                LineKind::SharedBranch
            } else {
                LineKind::Shared
            };
            let mut line = WalkLine::new(kind, Some(head.clone()), name);
            if proof && kind == LineKind::SharedBranch {
                line.origin = self.branch_origin(&head, width, work).await?;
            }
            line.stop = Some(stop);
            // The head of the side of a merge is no leaf, so the walk keeps no tip of it.
            line.first = leaf;
            lines.push(line);
        }
        let mut replay = proof.then(|| Replay::new(&root, width));
        let mut cache = None;
        let mut seen = BTreeSet::new();
        // The parent of the first check-in of each branch, the stop of each side line
        // and the merged check-in of each merge of stock Fossil, each of which must be
        // a check-in that the walk reads, or the root.
        let mut bases: Vec<String> = Vec::new();
        let mut kept: Vec<WalkedCommit> = Vec::new();
        let mut opened = 0u64;
        let mut read = 0usize;
        loop {
            if read >= stop {
                break;
            }
            for line in &mut lines {
                if line.head.is_some() {
                    continue;
                }
                let Some(hash) = line.cursor.take() else {
                    continue;
                };
                let kind = line.kind;
                let head = self
                    .read_walked(principal, hash, kind, proof, true, limits, work, parse)
                    .await?;
                // Only the private check-ins that Gossil wrote count against the bound of
                // the generations.
                opened += u64::from(!head.0.fossil_rules);
                if opened > walk.bound as u64 {
                    return Err(StorageError::state(MISMATCH));
                }
                // This check-in is the first parent of the one that waits on its line.
                if let Some(child) = line.waiting.take() {
                    let parent = head.0.commit.clone();
                    self.settle_checkin(
                        principal,
                        (child, &mut kept, line),
                        &parent,
                        (&root, &mut cache),
                        replay.as_mut().ok_or(StorageError::state(MISMATCH))?,
                        limits,
                        work,
                        parse,
                    )
                    .await?;
                }
                line.head = Some(head);
            }
            // The newest head goes first, and a W before an S when the two have one
            // date.
            let mut best: Option<(usize, f64, u8)> = None;
            for (index, line) in lines.iter().enumerate() {
                let Some((head, _)) = &line.head else {
                    continue;
                };
                let rank = match line.kind {
                    LineKind::Shared | LineKind::SharedBranch => 0,
                    LineKind::Branch => 1,
                };
                let julian = head.commit.julian;
                if best.is_none_or(|(_, j, r)| julian > j || (julian == j && rank > r)) {
                    best = Some((index, julian, rank));
                }
            }
            let Some((index, _, _)) = best else {
                break;
            };
            let (walked, length) = lines[index]
                .head
                .take()
                .ok_or(StorageError::state(MISMATCH))?;
            let kind = lines[index].kind;
            let hash = walked.commit.hash.clone();
            first_visit(&mut seen, &hash, &root.hash)?;
            // The next check-in of the line, or `None` at the root and at the first
            // check-in of a branch. The parse admits one parent or two.
            let next = match kind {
                LineKind::Shared => {
                    // A merge of stock Fossil names its second parent after the first.
                    let parent = if walked.fossil_rules {
                        walked
                            .commit
                            .parents
                            .first()
                            .ok_or(StorageError::state(EXACT_PARENTS))?
                            .as_str()
                    } else {
                        shared_parent(&walked.commit.parents)?
                    };
                    let stop = lines[index].stop.as_deref();
                    (parent != root.hash && Some(parent) != stop).then(|| parent.to_owned())
                }
                LineKind::Branch | LineKind::SharedBranch => walked
                    .start
                    .is_none()
                    .then(|| walked.commit.parents.first().cloned())
                    .flatten()
                    .filter(|parent| Some(parent) != lines[index].stop.as_ref()),
            };
            // A line of a compartment branch of a code branch that reaches a C which another
            // line reads ends there, as a fork of the notes (CBR-07).
            let joins = |parent: &String| {
                seen.contains(parent)
                    || lines.iter().enumerate().any(|(other, line)| {
                        other != index
                            && (line.cursor.as_ref() == Some(parent)
                                || [line.head.as_ref(), line.waiting.as_ref()]
                                    .into_iter()
                                    .flatten()
                                    .any(|(head, _)| head.commit.hash == *parent))
                    })
            };
            let next = match next {
                Some(parent)
                    if kind == LineKind::Branch
                        && lines[index].name.as_deref().is_some_and(fork_of_notes)
                        && joins(&parent) =>
                {
                    bases.push(parent);
                    None
                }
                other => other,
            };
            // A side line ends where it joins a line of the history.
            if next.is_none()
                && let Some(stop) = lines[index].stop.clone()
            {
                bases.push(stop);
            }
            // The first check-in of a branch follows a check-in that the walk must read
            // on another line, or the root.
            if walked.start.is_some()
                && matches!(kind, LineKind::Branch | LineKind::SharedBranch)
                && let Some(first) = walked.commit.parents.first()
            {
                bases.push(first.clone());
            }
            // The second parent of a merge of stock Fossil is a public check-in that
            // the walk must read on another line.
            if walked.fossil_rules
                && let [_, merged] = walked.commit.parents.as_slice()
            {
                bases.push(merged.clone());
            }
            lines[index].cursor = next.clone();
            read += 1;
            if proof {
                if next.is_some() {
                    lines[index].waiting = Some((walked, length));
                } else {
                    // The first parent is the root, the stop of a side line, or the
                    // check-in that the first check-in of a branch follows.
                    let parent = match kind {
                        LineKind::Shared | LineKind::SharedBranch
                            if lines[index].stop.is_some() =>
                        {
                            match lines[index].stop.clone() {
                                Some(stop) if stop != root.hash => {
                                    self.recorded_version(principal, &stop, limits, work, parse)
                                        .await?
                                }
                                _ => root.clone(),
                            }
                        }
                        LineKind::Shared => root.clone(),
                        LineKind::Branch | LineKind::SharedBranch => {
                            let first = walked
                                .commit
                                .parents
                                .first()
                                .ok_or(StorageError::state(EXACT_PARENTS))?
                                .clone();
                            if first == root.hash {
                                root.clone()
                            } else {
                                self.recorded_version(principal, &first, limits, work, parse)
                                    .await?
                            }
                        }
                    };
                    self.settle_checkin(
                        principal,
                        ((walked, length), &mut kept, &mut lines[index]),
                        &parent,
                        (&root, &mut cache),
                        replay.as_mut().ok_or(StorageError::state(MISMATCH))?,
                        limits,
                        work,
                        parse,
                    )
                    .await?;
                }
            } else {
                lines[index].first = false;
                if read > skip {
                    kept.push(walked);
                }
            }
        }
        let complete = lines
            .iter()
            .all(|line| line.cursor.is_none() && line.head.is_none() && line.waiting.is_none());
        if complete {
            // The version that the checkout is at must be a check-in of the history.
            for current in &walk.currents {
                current_on_line(true, current.as_ref(), &seen)?;
            }
            if proof {
                // The parent of the first check-in of each branch, and where each side
                // line joins, is a check-in that some line reads, or the root.
                for hash in &bases {
                    ensure(*hash == root.hash || seen.contains(hash), EXACT_PARENTS)?;
                }
            }
        }
        kept.reverse();
        walk.commits = kept;
        walk.read = read;
        walk.skipped = read.min(skip);
        walk.complete = complete;
        walk.replay = replay;
        Ok(())
    }

    /// Read where the branch of a leaf of a private branch starts, from the `branch`
    /// row of the leaf in `tagxref`.
    ///
    /// The proof replays the inherited rows of each later W with this origin, and
    /// checks at the end of the line that the first W of the branch is this one.
    /// # Arguments
    /// * `hash` - The hash of the leaf.
    /// * `width` - The ceiling of one value.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The RID of the first W of the branch and the date of its tag row, or `None`
    /// when the leaf has no such row, which the replay then refuses.
    /// # Errors
    /// Refuses SQL failures.
    async fn branch_origin(
        &mut self,
        hash: &str,
        width: usize,
        work: &mut Budget,
    ) -> Result<Option<(i64, f64)>, StorageError> {
        let rows = bounded_rows(
            self,
            "SELECT x.origid,CAST(x.mtime AS REAL) FROM tagxref x JOIN blob b ON b.rid=x.rid WHERE b.uuid=?1 AND x.tagid=8",
            vec![Value::Text(hash.into())],
            1,
            width,
            work,
        )
        .await?;
        Ok(origin_of(&rows))
    }

    /// Check one check-in of the proof against its parents, replay it, and keep it when
    /// it is the tip of its line.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `held` - The check-in and the length of its manifest, the check-ins kept, and
    ///   the line of the check-in.
    /// * `parent` - Its first parent.
    /// * `shared` - The shared root, and the cache of the last merged check-in read.
    /// * `replay` - The replay.
    /// * `limits` - The content and parser ceilings.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// Success after the check and the replay.
    /// # Errors
    /// The refusals of [`check_recorded_commit`] and of the replay.
    #[allow(
        clippy::too_many_arguments,
        reason = "one check of the proof takes the check-in, its parents and the ledgers"
    )]
    #[allow(
        clippy::type_complexity,
        reason = "the held check-in travels with the list that keeps it"
    )]
    async fn settle_checkin(
        &mut self,
        principal: &Principal,
        held: (
            (WalkedCommit, Option<usize>),
            &mut Vec<WalkedCommit>,
            &mut WalkLine,
        ),
        parent: &RecordedCommit,
        shared: (&RecordedCommit, &mut Option<RecordedCommit>),
        replay: &mut Replay,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<(), StorageError> {
        let ((mut walked, length), kept, line) = held;
        let (root, cache) = shared;
        let private = walked.private;
        let width = limits.parser.input_bytes;
        if matches!(line.kind, LineKind::Branch | LineKind::SharedBranch) {
            let name = line.name.clone().unwrap_or_default();
            let facts = self
                .branch_facts((&walked, &name), parent, root, width, work)
                .await?;
            let merged = self
                .foreign_merge(principal, &walked, (root, cache), limits, work, parse)
                .await?;
            // The rows of a later W name the first W of its branch, which the line
            // reaches last. A line whose first W differs from that origin differs.
            let origin = if walked.start.is_some() {
                let own = (walked.commit.rid, walked.commit.julian);
                if line.origin.is_some_and(|(rid, date)| {
                    rid != own.0
                        || super::native_stored_date(date) != super::native_stored_date(own.1)
                }) {
                    replay.differ_branch();
                }
                own
            } else {
                line.origin.unwrap_or((0, 0.0))
            };
            let parents = Parents {
                root,
                primary: parent,
                included: merged.as_ref(),
                private,
                branch: Some(BranchParent {
                    name: &name,
                    cancel: facts.cancel.as_deref(),
                    start: walked.start.is_some(),
                    origin,
                    close: walked.close,
                    extra: &facts.extra,
                }),
            };
            check_recorded_commit((&walked, length.unwrap_or_default()), parents, work, width)?;
            self.replay_checkin(replay, &mut walked, parents, work)
                .await?;
        } else {
            // A check-in of `trunk` is public, and only a merge of stock Fossil names
            // a second parent.
            ensure(!private, EXACT_PARENTS)?;
            let included = self
                .foreign_merge(principal, &walked, (root, cache), limits, work, parse)
                .await?;
            let parents = Parents {
                root,
                primary: parent,
                included: included.as_ref(),
                private,
                branch: None,
            };
            check_recorded_commit((&walked, length.unwrap_or_default()), parents, work, width)?;
            self.replay_checkin(replay, &mut walked, parents, work)
                .await?;
        }
        if line.first {
            line.first = false;
            walked.user = None;
            walked.comment = None;
            kept.push(walked);
        }
        Ok(())
    }

    /// Find the side lines, the public check-ins that no line reaches by first parents.
    /// A line of a branch other than `trunk` ends at the first check-in of the branch.
    ///
    /// They are a fork, a second leaf beside the tip, with the check-ins that only the
    /// fork reaches, such as the base of a branch, or the side of a merge, whose second
    /// parent is the only way to them. Each side line
    /// runs from its head back by first parents to the check-in where it joins another
    /// line. A side line may hold a check-in of Gossil on purpose: a commit of Gossil
    /// that a merge of stock Fossil took as its second parent, after a stock check-in
    /// took the leaf. The walk reads it as any other check-in, and
    /// [`Self::settle_checkin`] proves it against its parent.
    /// # Arguments
    /// * `ends` - The tip of each line.
    /// * `forks` - The other leaves of `trunk`.
    /// * `root` - The shared root.
    /// * `limits` - The ceilings of one value and of the count of check-ins.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The head of each side line, the check-in that ends it, and whether the head is a
    /// leaf.
    /// # Errors
    /// Refuses SQL failures.
    async fn side_lines(
        &mut self,
        ends: &[String],
        forks: &[String],
        root: &RecordedCommit,
        limits: AdmissionLimits,
        work: &mut Budget,
    ) -> Result<Vec<(String, String, bool)>, StorageError> {
        // A repository with no fork and no merge of stock Fossil has no side line, so
        // the walk pays for the search only then.
        let merges = bounded_scalar(
            self,
            "SELECT EXISTS(SELECT 1 FROM plink p WHERE p.isprim=0 AND NOT EXISTS(SELECT 1 FROM private v WHERE v.rid=p.cid))",
            vec![],
            work,
        )
        .await?;
        if forks.is_empty() && merges == 0 {
            return Ok(Vec::new());
        }
        let rows = bounded_rows(
            self,
            "WITH RECURSIVE main(rid) AS (SELECT b.rid FROM blob b WHERE b.uuid IN (SELECT value FROM json_each(?1)) UNION SELECT p.pid FROM plink p JOIN main m ON p.cid=m.rid WHERE p.isprim=1 AND NOT EXISTS(SELECT 1 FROM tagxref x WHERE x.rid=m.rid AND x.tagid=8 AND x.srcid=m.rid AND x.value<>'trunk')) SELECT CAST(b.uuid AS BLOB),(SELECT CAST(c.uuid AS BLOB) FROM plink p JOIN blob c ON c.rid=p.pid WHERE p.cid=e.objid AND p.isprim=1),EXISTS(SELECT 1 FROM leaf l WHERE l.rid=e.objid) FROM event e JOIN blob b ON b.rid=e.objid WHERE e.type='ci' AND e.objid<>?2 AND NOT EXISTS(SELECT 1 FROM private v WHERE v.rid=e.objid) AND e.objid NOT IN main ORDER BY e.objid",
            vec![
                Value::Text(serde_json::to_string(ends).map_err(|_| StorageError::state(EXACT_PARENTS))?),
                Value::Integer(root.rid),
            ],
            limits.parser.entries.saturating_add(1),
            limits.parser.input_bytes,
            work,
        )
        .await?;
        let mut side: BTreeMap<String, (String, bool)> = BTreeMap::new();
        for row in &rows {
            let [hash, parent, leaf] = columns(row, EXACT_PARENTS)?;
            let hash = text_value(hash, EXACT_PARENTS)?;
            let parent = text_value(parent, EXACT_PARENTS)?;
            side.insert(hash, (parent, matches!(leaf, Value::Integer(1))));
        }
        // A head is a side check-in that is the first parent of no other one.
        // Two side lines that share check-ins split them: the second ends where it
        // joins the first.
        let parents: BTreeSet<&String> = side.values().map(|(parent, _)| parent).collect();
        let mut claimed: BTreeSet<&String> = BTreeSet::new();
        let mut lines = Vec::new();
        for (head, (_, leaf)) in &side {
            if parents.contains(head) {
                continue;
            }
            claimed.insert(head);
            let mut stop = &side[head].0;
            while let Some((parent, _)) = side.get(stop).filter(|_| !claimed.contains(stop)) {
                claimed.insert(stop);
                stop = parent;
            }
            lines.push((head.clone(), stop.clone(), *leaf));
        }
        Ok(lines)
    }

    /// Tells whether a public check-in adds the tag `name` by a T card of its own
    /// manifest.
    ///
    /// A later card of the same tag on that check-in, such as a stock cancel, overwrites
    /// the row of `tagxref` that the T card wrote, so the manifest is then the only proof
    /// that the name is public. Each check-in whose manifest has a card of the tag keeps
    /// a row of `tagxref` for it, so the rule reads only the public check-ins with such a
    /// row.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `name` - The tag name with its `sym-` prefix.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// True when a public check-in has a `+` or `*` card of `name` in its manifest.
    /// # Errors
    /// Returns SQL, ceiling and parse failures.
    async fn public_checkin_adds(
        &mut self,
        principal: &Principal,
        name: &str,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<bool, StorageError> {
        let rows = bounded_rows(
            self,
            "SELECT DISTINCT CAST(b.uuid AS BLOB) FROM tagxref x JOIN tag t ON t.tagid=x.tagid JOIN blob b ON b.rid=x.rid JOIN event e ON e.objid=x.rid WHERE t.tagname=?1 AND e.type='ci' AND NOT EXISTS(SELECT 1 FROM private p WHERE p.rid=x.rid)",
            vec![Value::Text(name.to_owned())],
            usize::MAX,
            4096,
            work,
        )
        .await?;
        for row in rows {
            let hash = text_value(row.first().unwrap_or(&Value::Null), EXACT_PARENTS)?;
            let (_, _, bytes) = self.recorded_content(principal, &hash, work).await?;
            let manifest = parse_owned_recording_budgeted(self, bytes, parse, work).await?;
            if manifest.tags().iter().any(|tag| {
                let card = &tag.name().bytes;
                card.first()
                    .is_some_and(|sign| *sign == b'+' || *sign == b'*')
                    && card.get(1..) == Some(name.as_bytes())
            }) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Refuse a public artifact that shows private data, by the one rule of the public
    /// artifacts, which `verify` and each write run alike.
    ///
    /// The private ledger `g_private_ledger` holds the RID of each private artifact that
    /// Gossil wrote, and Gossil deletes the row in the transaction that makes the
    /// artifact public. So a row whose artifact is no longer in the table `private` is
    /// private work that stock Fossil made public: by `fossil publish`, or by a stock
    /// check-in of the bytes of a private file, whose crosslink removes the private mark.
    ///
    /// A public artifact that names a private one, as a tag target, a
    /// parent, a Q card or a file, would send that hash to a clone. The rule admits the
    /// empty file, and refuses each other file that a public check-in of another writer
    /// made public, by a push, a pull or a stock commit, with [`CHECKIN_RECOVERY`]. A
    /// public artifact
    /// with a `tagxref` row of the `tkt-` tag of a private task or project, which stock
    /// `fossil ticket change` writes, would send its ticket ID. Each such artifact is
    /// refused, the first by RID.
    ///
    /// The rule refuses a public artifact of stock Fossil that cancels, by a `-sym-` card,
    /// a tag name that only private artifacts name, because a push would send that name
    /// to a clone. Stock `fossil tag cancel` of a private tag writes such a control
    /// artifact. Stock `fossil branch new` from a check-in with a private tag writes such
    /// a check-in, because the new check-in cancels each tag of its basis. A name is not
    /// private when the manifest of a public check-in adds it, through
    /// [`Self::public_checkin_adds`], or
    /// when another public control artifact adds it. The rule accepts a public stock add
    /// of such a name, because the add publishes it. The scan of `tagxref` has no ceiling
    /// on the width of a row, so a long stock tag or branch name does not refuse the file.
    ///
    /// The rule also refuses each T card that this build does
    /// not read, through [`super::private_branch::refuse_unread_card`], and each event of
    /// a kind that it does not read, through
    /// [`super::stock_artifacts::refuse_unread_events`]. The rule reads every row of
    /// `blob`, `tagxref`, `plink`, `cherrypick` and `mlink` with an index, so its cost
    /// grows with the history. A read shows the artifact, unless the check of a checkout
    /// registration refuses.
    ///
    /// Last, after the private ledger, the rule checks the config rows
    /// `gossil-branch:NAME` through [`super::branches::refuse_branch_rows`].
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// Success when no such artifact exists, `g_receive` matches `rcvfrom` and each
    /// branch row is valid.
    /// # Errors
    /// Refuses a row of `g_receive` with no `rcvfrom` row of the same time, and a
    /// receive record with the user ID 0 that `g_receive` lacks. Refuses the first such
    /// artifact by its hash, with the hash that it names or the public check-in that holds
    /// it, and the recovery. Refuses a row of the private ledger that names no artifact. Refuses a public stock cancel of a private tag name, in a
    /// control artifact or in a check-in, by the artifact and the name. Refuses a T card
    /// or an event that this build does not read, by its kind. Refuses a branch row with a
    /// bad value or name, and a branch row whose branch holds a private check-in, by the
    /// branch. Also returns SQL failures.
    pub(super) async fn refuse_exposed(
        &mut self,
        principal: &Principal,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<(), StorageError> {
        // One statement with its own `LIMIT 1`, so the scan of `blob` runs once, and not
        // a second time to count the rows as `bounded_rows` does.
        work.charge_decoded(EXPOSED_ARTIFACT.len().saturating_add(640))?;
        let rows = self.query_bound(EXPOSED_ARTIFACT, vec![]).await?;
        validate_retained_rows(&rows, rows.len(), 4096)?;
        charge_retained_text(&rows, work)?;
        let first = rows.first();
        let first_rid = match first.and_then(|row| row.first()) {
            Some(Value::Integer(rid)) => *rid,
            _ => i64::MAX,
        };
        // The names of tags that a private artifact names: each card of a private control
        // artifact, and each `tagxref` row of a private source, such as a T card of a private
        // check-in. A name is public when a public artifact adds it, by a public check-in or
        // by a public control artifact other than the one that the rule checks.
        let mut private_names = BTreeSet::new();
        let mut public_names = BTreeSet::new();
        let mut public_adds: Vec<(String, String)> = Vec::new();
        for row in bounded_rows(
            self,
            "SELECT DISTINCT CAST(t.tagname AS BLOB),x.srcid IN(SELECT rid FROM private) FROM tagxref x JOIN tag t ON t.tagid=x.tagid WHERE t.tagname GLOB 'sym-*' AND (x.srcid IN(SELECT rid FROM private) OR (x.tagtype>0 AND EXISTS(SELECT 1 FROM event e WHERE e.objid=x.srcid AND e.type='ci')))",
            vec![],
            usize::MAX,
            // A tag name has no ceiling of its own, and the ledger bounds the text that
            // the scan keeps.
            usize::MAX,
            work,
        )
        .await?
        {
            let name = text_value(row.first().unwrap_or(&Value::Null), EXACT_PARENTS)?;
            if row.get(1) == Some(&Value::Integer(1)) {
                private_names.insert(name);
            } else {
                public_names.insert(name);
            }
        }
        let mut stock_cards: Vec<(String, String, String)> = Vec::new();
        // `tagxref` keeps only the newest card of a tag, so the rule reads the T cards of
        // each control artifact up to the first row that SQL found, from the tag-check
        // table. It parses only a control artifact with no valid row there. The rule checks
        // each public one by the rules of Fossil, whoever wrote it.
        let controls = self
            .control_cards(principal, first_rid, work, parse)
            .await?;
        // The loop of the check-ins below reads many artifacts and writes no table that
        // the check of the principal reads, so it checks the principal once.
        self.validate_recording_principal_budgeted(principal, work)
            .await?;
        for control in &controls {
            let (hash, public) = (&control.hash, control.public);
            for card in &control.cards.cards {
                let name = String::from_utf8_lossy(&card.name).into_owned();
                super::private_branch::refuse_unread_card(hash, &name, public)?;
                let target = card
                    .target
                    .as_deref()
                    .map(|target| String::from_utf8_lossy(target).into_owned())
                    .unwrap_or_default();
                if let Some(bare) = name.get(1..).filter(|bare| bare.starts_with("sym-")) {
                    if !public {
                        private_names.insert(bare.to_owned());
                    } else if name.starts_with('-') {
                        stock_cards.push((
                            bare.to_owned(),
                            hash.clone(),
                            control.cards.subject(hash),
                        ));
                    }
                    if public && !name.starts_with('-') {
                        public_adds.push((bare.to_owned(), hash.clone()));
                    }
                }
                if public && self.artifact_is_private(&target, work).await? {
                    return Err(StorageError::state(format!(
                        "the public control artifact {hash} names the private check-in {target}, so a push from this file would send that hash to a clone; stock fossil branch close and fossil branch reopen of a private branch write such an artifact. Do not push this file. Restore the backup that you made before you ran stock Fossil on it with gos v backup --repository REPO --restore BACKUP, then close or reopen the private branch with gos v branch close or gos v branch reopen, which keep the artifact private"
                    )));
                }
            }
        }
        // A stock `fossil branch new` cancels each tag of its basis by a `-sym-` card of
        // the new check-in, so the rule also reads each public stock check-in whose parent
        // has a tag of a private source, or whose own row of `tagxref` is a cancel.
        // The refusal of the first row that SQL found covers each check-in from that row on.
        // The cheap terms come first, in a materialized set of the public check-ins, of
        // any writer. `tagxref` has no index on `srcid`, so the last term reads every
        // `sym-` row. When the query ran that term for each check-in of a long history, its
        // cost grew as the square of the history.
        for row in bounded_rows(
            self,
            "WITH stock(objid,uuid) AS MATERIALIZED (SELECT e.objid,b.uuid FROM event e JOIN blob b ON b.rid=e.objid WHERE e.type='ci' AND e.objid<?1 AND NOT EXISTS(SELECT 1 FROM private p WHERE p.rid=e.objid)) SELECT DISTINCT CAST(s.uuid AS BLOB) FROM stock s WHERE EXISTS(SELECT 1 FROM plink l JOIN tagxref x ON x.rid=l.pid JOIN tag t ON t.tagid=x.tagid WHERE l.cid=s.objid AND t.tagname GLOB 'sym-*' AND x.srcid IN(SELECT rid FROM private)) OR EXISTS(SELECT 1 FROM tagxref x JOIN tag t ON t.tagid=x.tagid WHERE x.srcid=s.objid AND x.tagtype=0 AND t.tagname GLOB 'sym-*')",
            vec![Value::Integer(first_rid)],
            usize::MAX,
            4096,
            work,
        )
        .await?
        {
            let hash = text_value(row.first().unwrap_or(&Value::Null), EXACT_PARENTS)?;
            let bytes = self.recorded_bytes_of_checked_principal(&hash, work).await?;
            let artifact = parse_owned_recording_budgeted(self, bytes, parse, work).await?;
            for tag in artifact.tags() {
                let name = String::from_utf8_lossy(&tag.name().bytes).into_owned();
                if let Some(bare) = name.strip_prefix('-').filter(|bare| bare.starts_with("sym-")) {
                    stock_cards.push((bare.to_owned(), hash.clone(), foreign_subject(&artifact, &hash)));
                }
            }
        }
        // A public stock cancel of a tag that only private artifacts name would
        // send that name to a clone, as `fossil tag cancel` of a private tag does. A public
        // add of such a name is a choice to publish the name, so the rule leaves it.
        for (name, hash, subject) in &stock_cards {
            let public_elsewhere = public_names.contains(name)
                || public_adds
                    .iter()
                    .any(|(added, by)| added == name && by != hash);
            if private_names.contains(name)
                && !public_elsewhere
                && !self
                    .public_checkin_adds(principal, name, work, parse)
                    .await?
            {
                let bare = name.trim_start_matches("sym-");
                return Err(StorageError::state(format!(
                    "{} is public and cancels the private tag {bare:?}, so a push from this file would send that name to a clone; stock fossil tag cancel of a private tag, and stock fossil branch new from a check-in that has one, write such an artifact. Do not push this file. Restore the backup that you made before you ran stock Fossil on it with gos v backup --repository REPO --restore BACKUP, run fossil purge artifacts with its hash in each stock clone that holds it, change private tags only with gos v tag add and gos v tag cancel, and start a branch from such a check-in with gos v branch new",
                    subject
                )));
            }
        }
        let Some(row) = first else {
            super::stock_artifacts::refuse_unread_events(self, work).await?;
            // Gossil writes `rcvfrom` with the user ID 0, and stock Fossil with the user of
            // its command, so each record with the user ID 0 is one of `g_receive`.
            if bounded_scalar(
            self,
            "SELECT EXISTS(SELECT 1 FROM g_receive g WHERE NOT EXISTS(SELECT 1 FROM rcvfrom r WHERE r.rcvid=g.rcvid AND r.mtime=g.mtime AND r.uid=0)) OR EXISTS(SELECT 1 FROM rcvfrom r WHERE r.uid=0 AND NOT EXISTS(SELECT 1 FROM g_receive g WHERE g.rcvid=r.rcvid))",
            vec![],
            work,
        )
        .await?
            != 0
        {
            return Err(StorageError::state(
                "the receive records of Gossil in g_receive differ from rcvfrom, which only an edit of the file by hand does; restore a backup with gos v backup --repository REPO --restore BACKUP",
            ));
        }
            // A ticket of Gossil is public only as a published Git entry, and each attachment
            // has the privacy of its ticket and of its payload.
            if let Some(error) = self.published_ticket_refusal().await? {
                return Err(error);
            }
            if let Some(error) = self.attachment_privacy_refusal().await? {
                return Err(error);
            }
            // Check the privacy of each branch after the ledger, so that the refusal of a
            // stock `fossil publish` of a private branch names the artifact that it published.
            return super::branches::refuse_branch_rows(self, work).await;
        };
        let text = |index: usize| {
            row.get(index)
                .and_then(|value| text_value(value, EXACT_PARENTS).ok())
                .unwrap_or_default()
        };
        let (artifact, named, kind, user, date) = (text(2), text(3), text(4), text(5), text(6));
        let subject = format!("the public {} {artifact} (by {user}, {date})", text(7));
        Err(StorageError::state(match row.get(1) {
            Some(Value::Integer(2)) => format!(
                "{subject} names the private {kind} {named} as a parent, so a clone would hold that hash. Do not push this file. {FOREIGN_RECOVERY}"
            ),
            Some(Value::Integer(3)) => format!(
                "{subject} names the private {kind} {named} in a cherry-pick Q card, so a push from this file would send that hash. {EXPOSED_RECOVERY}"
            ),
            Some(Value::Integer(4)) => format!(
                "{subject} names the private file {named}, so a push from this file would send it. {EXPOSED_RECOVERY}"
            ),
            Some(Value::Integer(6)) => format!(
                "{subject} names the ticket of the private task or project {named}, so a push from this file would send its ticket ID to a clone; stock fossil ticket change of a private task writes such an artifact. Do not push this file. Restore the backup that you made before you ran stock Fossil on it with gos v backup --repository REPO --restore BACKUP, run fossil purge artifacts with its hash in each stock clone that holds it, and change tasks only with gos i"
            ),
            Some(Value::Integer(7)) => format!(
                "the private ledger names the RID {}, which no artifact holds; gos v purge deletes the ledger row of each artifact that it removes, so only an edit of the file by hand or a stock fossil purge leaves one. Restore a backup with gos v backup --repository REPO --restore BACKUP",
                row.first()
                    .and_then(Value::as_integer)
                    .copied()
                    .unwrap_or_default()
            ),
            _ if !named.is_empty() => format!(
                "the file {artifact} is in the private ledger, as private content that Gossil wrote, and the public check-in {named} (by {user}, {date}) names it, so Fossil made it public without a publication by Gossil; a push from this file would send it. {CHECKIN_RECOVERY}"
            ),
            _ => format!(
                "the artifact {artifact} is in the private ledger, as private content that Gossil wrote, and it is no longer in the table private of Fossil, as after a stock fossil publish; a push from this file would send it. {PUBLISHED_RECOVERY}"
            ),
        }))
    }

    /// Read the second parent of a merge that stock Fossil wrote on a shared branch.
    ///
    /// Fossil drops a private merge parent from a public check-in, so the second parent
    /// must be public. The walk reads it on its own line.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `walked` - The check-in.
    /// * `shared` - The shared root, and the cache of the last S read.
    /// * `limits` - The content and parser ceilings.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// The second parent with its files, or `None` for a check-in of Gossil or one with
    /// one parent.
    /// # Errors
    /// Refuses a private second parent, and the refusals of the read.
    async fn foreign_merge(
        &mut self,
        principal: &Principal,
        walked: &WalkedCommit,
        shared: (&RecordedCommit, &mut Option<RecordedCommit>),
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<Option<RecordedCommit>, StorageError> {
        let (root, cache) = shared;
        let [_, merged] = walked.commit.parents.as_slice() else {
            return Ok(None);
        };
        if !walked.fossil_rules {
            return Ok(None);
        }
        // A write and `verify` refused a private parent in `refuse_exposed` before the
        // walk.
        self.included_version(principal, merged, root, cache, limits, work, parse)
            .await
            .map(Some)
    }

    /// Validate that the history is exactly an initialized repository and its private recordings.
    ///
    /// It first proves every stored artifact and every delta chain through
    /// [`WriteTransaction::prove_content_storage`]. The walk then checks and replays
    /// each check-in, newest first, and the issues are admitted. A failure of the
    /// replay and a difference that the walk found wait until then, so the phases of
    /// the proof report in the order of the earlier proof, which read each table whole.
    /// The tables are then counted and read in pages.
    /// # Arguments
    /// * `principal` - Owner authenticated by the enclosing catalog 25 admission.
    /// * `shared_hash` - Immutable empty public S authenticated by that admission.
    /// * `limits` - Whole-operation content/parser ceilings.
    /// * `work` - Caller-owned cumulative content/SQL/hash allowance.
    /// * `parse` - Caller-owned cumulative parser compartments.
    /// # Returns
    /// The shared root, the newest check-in, the count of check-ins and the branch,
    /// after complete projection/provenance validation.
    /// # Errors
    /// Rejects every unsupported history, foreign row, stale receipt, malformed
    /// projection, tracking/scope mismatch, corrupt or looping content storage,
    /// exhausted bound and native SQL failure.
    pub(super) async fn validate_recorded_history(
        &mut self,
        principal: &Principal,
        shared_hash: &str,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<RecordedHistory, StorageError> {
        self.recording_preflight(limits, work).await?;
        self.prove_content_storage(work).await?;
        // The rule and the proof of the control artifacts read the tag-check table, so
        // the proof first compares it with a full parse.
        self.prove_control_cards(principal, work, parse).await?;
        // The one rule of the public artifacts, which each write runs too.
        self.refuse_exposed(principal, work, parse).await?;
        let width = limits.parser.input_bytes;
        // A control artifact that sets a tag of stock Fossil is refused by the name of
        // its tag, before the walk finds the rows that the tag gave a check-in.
        let mut controls = self.admit_controls(principal, limits, work, parse).await?;
        // The wiki pages of stock Fossil, and a refusal that names any other kind of
        // artifact that only stock Fossil writes.
        let wiki = self.admit_wiki(principal, limits, work, parse).await?;
        // The walk checks each check-in against its parent, and replays it. It keeps
        // the newest check-in only.
        let Walk {
            shared,
            commits,
            read,
            replay,
            ..
        } = self
            .walk_recorded_history(
                principal,
                shared_hash,
                limits,
                work,
                parse,
                Reach::Proof,
                None,
            )
            .await?;
        let replay = replay.ok_or_else(|| StorageError::state("recording replay missing"))?;
        let issues = self.admit_issues(principal, limits, work, parse).await?;
        self.admit_project_binding(work).await?;
        let clusters = self.admit_clusters(principal, width, work, parse).await?;
        // A failure of the replay, then a difference that the walk found, comes after
        // the checks of the issues, as in the order of the phases of the proof.
        let facts = replay.finish(&clusters.rids, &issues.owned_rids(), &controls.rids)?;
        // Each card `T +closed *` or `T +sym-NAME *` of a check-in gives the row of its
        // tag, unless a later control artifact replaced it. Each newest control
        // artifact of a check-in and a tag gives the row of its card, as Fossil's
        // `tag_insert` keeps the newest.
        let mut expected: BTreeMap<(i64, String), Vec<Value>> = BTreeMap::new();
        // The rows of stock Fossil hold its own sums of the Julian day, which can differ
        // from those of Gossil in the last bits, so their dates match when near.
        let mut stock_dates: BTreeSet<(i64, String)> = BTreeSet::new();
        for own in &facts.own_tags {
            let key = (own.rid, own.tagname.clone());
            if let Some(control) = controls.newest.get(&key) {
                ensure(
                    control.julian > own.julian,
                    "recording native projection differs",
                )?;
                continue;
            }
            let rid = Value::Integer(own.rid);
            if facts.public.iter().any(|(public, _)| *public == own.rid) {
                stock_dates.insert(key.clone());
            }
            expected.insert(
                key,
                vec![
                    Value::Integer(1),
                    rid.clone(),
                    rid.clone(),
                    own.value.clone().map_or(Value::Null, Value::Text),
                    super::native_stored_date(own.julian),
                    rid,
                ],
            );
        }
        for ((rid, tagname), control) in &controls.newest {
            let own = Value::Integer(*rid);
            stock_dates.insert((*rid, tagname.clone()));
            expected.insert(
                (*rid, tagname.clone()),
                vec![
                    Value::Integer(control.tagtype),
                    Value::Integer(control.control),
                    own.clone(),
                    control.value.clone().map_or(Value::Null, Value::Text),
                    super::native_stored_date(control.julian),
                    own,
                ],
            );
        }
        for ((rid, tagname), row) in &expected {
            let held = bounded_rows(
                self,
                "SELECT x.tagtype,x.srcid,x.origid,x.value,x.mtime,x.rid FROM tagxref x JOIN tag t ON t.tagid=x.tagid WHERE x.rid=?1 AND t.tagname=?2",
                vec![Value::Integer(*rid), Value::Text(tagname.clone())],
                2,
                width,
                work,
            )
            .await?;
            let same = match held.as_slice() {
                [held] if stock_dates.contains(&(*rid, tagname.clone())) => {
                    held.len() == row.len()
                        && held.iter().zip(row).enumerate().all(|(index, (a, b))| {
                            if index == 4 {
                                a == b || matches!(b, Value::Real(b) if near_date(a, *b))
                            } else {
                                a == b
                            }
                        })
                }
                [held] => held == row,
                _ => false,
            };
            ensure(same, "recording native projection differs")?;
        }
        controls.targets = expected.len();
        // The fingerprint names the newest receipt when a commit or an update wrote it.
        let receipts: BTreeSet<i64> = facts
            .checkins
            .iter()
            .map(|(_, receipt)| *receipt)
            .chain(issues.receipts())
            .chain(clusters.receipts.iter().copied())
            .chain(controls.receipts.iter().copied())
            .collect();
        // The tags that the check-ins and the control artifacts name for the first time,
        // each at its receipt: the name of a new branch, then a tag of an S or a W.
        // The tag `closed` is one of the 12 built-in tags.
        let names: Vec<(i64, i64, u8, String)> = facts
            .branch_names
            .iter()
            .map(|(receipt, order, name)| (*receipt, *order, 0, name.clone()))
            .chain(
                facts
                    .own_tags
                    .iter()
                    .map(|own| (own.receipt, own.order, 1, own.tagname.clone())),
            )
            .chain(
                controls
                    .first_use
                    .iter()
                    .map(|(receipt, order, name)| (*receipt, *order, 0, name.clone())),
            )
            .filter(|(_, _, _, name)| {
                name.starts_with("sym-")
                    || super::recording_manifest::CardKind::of_tag(name).is_some()
            })
            .chain(
                wiki.first_use
                    .iter()
                    .map(|(receipt, rid, name)| (*receipt, *rid, 0, name.clone())),
            )
            .collect();
        let (tags, tag_groups) = assign_tags(&issues.facts, &names);
        // The root is a leaf until the first check-in of `trunk` follows it.
        let trunk = commits
            .iter()
            .any(|walked| !walked.private && !walked.branch);
        let history = RecordedHistory {
            shared,
            commits: commits.into_iter().map(|walked| walked.commit).collect(),
            checkins: read,
        };
        // The leaves are the tip of each line: `trunk`, or the root before its first
        // check-in, and each private or shared branch. The root stays a leaf beside the
        // other lines, since no check-in of its branch follows it.
        let mut leaves: Vec<i64> = history.commits.iter().map(|commit| commit.rid).collect();
        if !trunk {
            leaves.push(history.shared.rid);
        }
        leaves.sort_unstable();
        let leaves = leaves
            .into_iter()
            .map(|rid| vec![Value::Integer(rid)])
            .collect();
        self.expect_shared_tables(
            SharedTables {
                shared_rid: history.shared.rid,
                shared_hash: history.shared.hash.clone(),
                shared_receipt: history.shared.receipt,
                replay: facts,
                tags,
                tag_groups,
                leaves,
                clusters,
                controls,
                wiki,
            },
            &issues,
            width,
            work,
        )
        .await?;
        // Each checkout is checked against the history: its head, its tree, its keys,
        // its journal and its undo state.
        let count = self.checkout_inventory().await?;
        let checkouts = bounded_rows(
            self,
            "SELECT checkout_id,CASE WHEN head IS NOT ?1 THEN head END,generation,pending_version FROM g_checkout ORDER BY checkout_id",
            vec![Value::Text(history.shared.hash.clone())],
            count,
            width,
            work,
        )
        .await?;
        for row in &checkouts {
            self.validate_checkout_history(
                principal,
                (&history, &receipts),
                row,
                limits,
                work,
                parse,
            )
            .await?;
        }
        Ok(history)
    }

    /// Check one checkout against the history that the full proof walked: its
    /// version, its tree, its keys, its journal and its undo state.
    /// # Arguments
    /// * `principal` - Owner authenticated by the enclosing admission.
    /// * `history` - The history that the walk kept, and the receipts of its check-ins.
    /// * `row` - The ID, the current version and the counters of the checkout.
    /// * `limits` - Whole-operation content/parser ceilings.
    /// * `work` - Caller-owned cumulative content/SQL/hash allowance.
    /// * `parse` - Caller-owned cumulative parser compartments.
    /// # Returns
    /// Success when every fact of the checkout fits the history.
    /// # Errors
    /// Rejects every fact of the checkout that differs, and exhausted bounds.
    async fn validate_checkout_history(
        &mut self,
        principal: &Principal,
        history: (&RecordedHistory, &BTreeSet<i64>),
        row: &[Value],
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<(), StorageError> {
        let (history, receipts) = history;
        let width = limits.parser.input_bytes;
        let rows = vec![row.to_vec()];
        let CheckoutFacts {
            checkout_id,
            cursor: current,
            generation,
            pending,
        } = checkout_facts(&rows)?;
        let (generation, pending) = (*generation, *pending);
        // The checkout can be at an older version than a tip, after an update. The
        // walk kept only the tips, so an older version is read again.
        let older;
        let selected = match &current {
            None => &history.shared,
            Some(head) => match history.commits.iter().find(|tip| tip.hash == *head) {
                Some(tip) => tip,
                None => {
                    older = self
                        .recorded_version(principal, head, limits, work, parse)
                        .await?;
                    &older
                }
            },
        };
        // The racy stamp, the default user and the undo keys may stand beside the
        // three native keys.
        let vars = super::undo::without_undo_keys(super::default_user::without_default_user(
            super::edits::without_racy_stamp(
                bounded_rows(
                    self,
                    "SELECT name,value FROM g_vvar WHERE checkout_id=?1 ORDER BY name",
                    vec![Value::Text(checkout_id.to_owned())],
                    9,
                    width,
                    work,
                )
                .await?,
            )?,
        )?);
        // Admission at open refuses another count first, so this guards a changed database.
        ensure(vars.len() == 3, "recording native checkout keys")?;
        let current = vars
            .iter()
            .find(|r| r.first() == Some(&Value::Text("fingerprint".into())))
            .ok_or_else(|| StorageError::state("recording fingerprint missing"))?;
        let [_, Value::Text(fingerprint)] = current.as_slice() else {
            return Err(StorageError::state("recording fingerprint type"));
        };
        let witness = self
            .verify_recording_fingerprint(fingerprint, width, work)
            .await?;
        // Registration, each commit and each update take the newest receipt, as
        // Fossil's db_set_checkout does. It belongs to the shared root, a check-in, an
        // issue or a cluster that a stock pull wrote. It is never older than the
        // receipt of the version of the checkout.
        let witnessed = witness >= selected.receipt
            && (witness == history.shared.receipt || receipts.contains(&witness));
        if !witnessed {
            return Err(StorageError::state("recording current receipt relation"));
        }
        let mut expected_vars = vec![
            vec![Value::Text("checkout".into()), Value::Integer(selected.rid)],
            vec![
                Value::Text("checkout-hash".into()),
                Value::Text(selected.hash.clone()),
            ],
            vec![
                Value::Text("fingerprint".into()),
                Value::Text(fingerprint.clone()),
            ],
        ];
        // Native CLOB affinity stores the checkout integer as decimal TEXT.
        expected_vars[0][1] = Value::Text(selected.rid.to_string());
        if vars != expected_vars {
            return Err(StorageError::state("recording native checkout selection"));
        }
        self.validate_recorded_tracking(checkout_id, selected, generation, pending, limits, work)
            .await?;
        // The working files of each private compartment hold the tree of the check-in C
        // of that compartment that the working copy shows.
        self.validate_compartment_rows(principal, checkout_id, limits, work, parse)
            .await?;
        self.check_journal_state(checkout_id, width, work).await?;
        self.check_undo_state(checkout_id, width, work).await?;
        Ok(())
    }

    /// Verify recorded and newly added tracking rows against the selected full tree.
    ///
    /// The one head of the working copy, in `head`, is the selected version.
    /// # Arguments
    /// * `checkout` - Sole independently authenticated checkout identity.
    /// * `selected` - The exact manifest of the head, or the root.
    /// * `generation` - Exact private manifest count.
    /// * `pending` - Persisted mutation counter, bounded by reachable minimum steps.
    /// * `limits` - Complete finite inventory/path ceilings.
    /// * `work` - Shared operation allowance.
    /// # Returns
    /// Success after it accepts all recorded rows, some of them marked removed, and the
    /// zero-RID new additions.
    /// # Errors
    /// Rejects a head that differs, unsupported scalar/null fields, missing tree
    /// entries, aliases, foreign rows, duplicate IDs and exhausted bounds.
    pub(super) async fn validate_recorded_tracking(
        &mut self,
        checkout: &str,
        selected: &RecordedCommit,
        generation: i64,
        pending: i64,
        limits: AdmissionLimits,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        // Rule 5 of the proof of a purged history: no working copy has its code at a
        // version whose file a purge removed. A C that it shows may hold a purged
        // working file, which `working_part` leaves out of its rows.
        if let Some(file) = selected.files.iter().find(|file| file.rid == 0) {
            return Err(StorageError::state(super::purge::shown_tombstone(
                checkout,
                &selected.hash,
                &file.path,
            )));
        }
        let headed = bounded_scalar(
            self,
            "SELECT count(*) FROM g_checkout WHERE checkout_id=?1 AND head IS ?2",
            vec![
                Value::Text(checkout.into()),
                Value::Text(selected.hash.clone()),
            ],
            work,
        )
        .await?;
        if headed != 1 {
            return Err(StorageError::state(
                "recording checkout heads differ from the selected version",
            ));
        }
        // A row of the code has the version of the head. A row of a compartment has the
        // version of the check-in of that compartment that the working copy shows, or 0
        // before its first, and `validate_compartment_rows` checks it against that tree.
        let bad=bounded_scalar(self,"SELECT EXISTS(SELECT 1 FROM g_vfile WHERE checkout_id=?1 AND (typeof(id)<>'integer' OR id<=0 OR typeof(vid)<>'integer' OR (compartment IS NULL AND vid<>?2) OR (compartment IS NOT NULL AND vid<>coalesce((SELECT b.rid FROM g_checkout_compartment c JOIN blob b ON b.uuid=c.head WHERE c.checkout_id=g_vfile.checkout_id AND c.compartment_id=g_vfile.compartment),0)) OR typeof(chnged)<>'integer' OR chnged<>0 OR typeof(deleted)<>'integer' OR deleted NOT IN(0,1) OR typeof(isexe)<>'integer' OR isexe NOT IN(0,1) OR typeof(islink)<>'integer' OR islink<>0 OR typeof(rid)<>'integer' OR rid<0 OR typeof(mrid)<>'integer' OR mrid<>rid OR typeof(mtime)<>'integer' OR typeof(pathname)<>'text' OR origname IS NOT NULL OR mhash IS NOT NULL OR typeof(inode) NOT IN('integer','null') OR typeof(ctime) NOT IN('integer','null') OR (inode IS NULL)<>(ctime IS NULL)))",vec![Value::Text(checkout.into()),Value::Integer(selected.rid)],work).await?;
        if bad != 0 {
            return Err(StorageError::state("recording unsupported tracked state"));
        }
        let rows = bounded_rows(
            self,
            "SELECT id,pathname,rid,isexe,deleted,compartment IS NOT NULL FROM g_vfile WHERE checkout_id=?1 ORDER BY id",
            vec![Value::Text(checkout.into())],
            limits.parser.entries,
            limits.parser.input_bytes,
            work,
        )
        .await?;
        let bounds = super::tracking::TrackingLimits {
            paths: limits.parser.entries,
            path_bytes: limits.parser.input_bytes,
            components: limits.parser.entries,
            retained_bytes: limits.content.max_total_decoded_bytes,
            io_buffer_bytes: 4096,
        };
        let mut names = BTreeSet::new();
        let mut recorded = BTreeSet::new();
        let by_path: BTreeMap<&str, &RecordedFile> = selected
            .files
            .iter()
            .map(|f| (f.path.as_str(), f))
            .collect();
        let mut any_removed = false;
        for (index, row) in rows.iter().enumerate() {
            let owned = matches!(row.get(5), Some(Value::Integer(1)));
            let TrackedFacts {
                id,
                path,
                rid,
                mode,
                removed,
            } = tracked_facts(row.get(..5).unwrap_or_default())?;
            if *id != index as i64 + 1 {
                return Err(StorageError::state("recording tracked row identity"));
            }
            super::tracking::capture::checked_path(path, bounds)?;
            // Only the paths that stay tracked may not alias. A path that `rm` marked
            // leaves at the next commit, so a new path may alias it, as in Fossil.
            if *removed == 0 {
                let folded = path.to_ascii_lowercase();
                if super::tracking::folded_alias(&names, &folded) {
                    return Err(StorageError::state("recording tracked alias"));
                }
                names.insert(folded);
            }
            // A working file of a compartment is checked against the check-in of its
            // compartment, by `validate_compartment_rows`.
            if owned {
                any_removed |= *removed != 0;
                continue;
            }
            let prior = by_path.get(path.as_str());
            // A row that `rm` marked names a file of the current check-in. An added
            // path that `rm` names loses its row at once, as in Fossil.
            match prior {
                Some(file) if *rid == file.rid && *mode == file.mode => {
                    recorded.insert(path.clone());
                    any_removed |= *removed != 0;
                }
                None if *rid == 0 && *removed == 0 => (),
                _ => return Err(StorageError::state("recording tracked/manifest mismatch")),
            }
        }
        if recorded.len() != selected.files.len() {
            return Err(StorageError::state("recording selected file missing"));
        }
        // A commit adds the number of its check-ins to both counters, so the steps
        // before it stay counted. The first check-in needs an add before it. A checkout
        // whose first step is an update gets that step, and one more, from that update.
        // A marked file was recorded, so its `rm` came after a check-in and needs one
        // more step.
        let minimum = if generation == 0 {
            i64::from(!rows.is_empty())
        } else {
            generation
                .checked_add(1)
                .and_then(|n| n.checked_add(i64::from(any_removed)))
                .ok_or_else(|| StorageError::state("recording minimum counter overflow"))?
        };
        // Before the first check-in, a checkout that tracks nothing has version 0. After
        // it, a commit that removed the last file leaves no row and a higher version.
        if pending < minimum || (generation == 0 && rows.is_empty() && pending != 0) {
            return Err(StorageError::state("recording pending counter unreachable"));
        }
        Ok(())
    }

    /// Compute the version-one native checksum using one exact retained witness.
    /// # Arguments
    /// * `receipt` - Positive exact receive row ID, never silently replaced by latest.
    /// * `max` - Finite raw-field and conservative SQL conversion bound.
    /// * `work` - Borrowed cumulative ledger.
    /// # Returns
    /// Canonical decimal witness, slash and lowercase native MD5 checksum.
    /// # Errors
    /// Rejects absent/malformed receipt, oversized conversion, NULL date or limits.
    pub(super) async fn recording_fingerprint(
        &mut self,
        receipt: i64,
        max: usize,
        work: &mut Budget,
    ) -> Result<String, StorageError> {
        if receipt <= 0 || i32::try_from(receipt).is_err() {
            return Err(StorageError::state("recording fingerprint witness"));
        }
        let size=bounded_scalar(self,"SELECT coalesce(length(CAST(uid AS BLOB)),0)+coalesce(length(CAST(mtime AS BLOB)),0)+coalesce(length(CAST(nonce AS BLOB)),0)+coalesce(length(CAST(ipaddr AS BLOB)),0) FROM rcvfrom WHERE rcvid=?1",vec![Value::Integer(receipt)],work).await?;
        if size < 0
            || (size as u64)
                .checked_mul(2)
                .and_then(|n| n.checked_add(128))
                .is_none_or(|n| n > max as u64)
        {
            return Err(StorageError::state(
                "recording fingerprint conversion bound",
            ));
        }
        let rows=bounded_rows(self,"SELECT CAST(quote(uid) AS BLOB),CAST(datetime(mtime) AS BLOB),CAST(quote(nonce) AS BLOB),CAST(quote(ipaddr) AS BLOB) FROM rcvfrom WHERE rcvid=?1",vec![Value::Integer(receipt)],1,max,work).await?;
        fingerprint_from_conversion(&rows, receipt, work)
    }

    /// Verify an embedded witness independently of current-head receipt policy.
    /// # Arguments
    /// * `fingerprint` - Exact persisted witness/checksum spelling.
    /// * `max` - Finite SQL conversion ceiling.
    /// * `work` - Borrowed whole-operation ledger.
    /// # Returns
    /// The exact embedded witness after native checksum validation.
    /// # Errors
    /// Rejects noncanonical spelling, missing receipt, mismatch or exhausted limits.
    pub(super) async fn verify_recording_fingerprint(
        &mut self,
        fingerprint: &str,
        max: usize,
        work: &mut Budget,
    ) -> Result<i64, StorageError> {
        work.charge_decoded(fingerprint.len())?;
        let (prefix, digest) = fingerprint
            .split_once('/')
            .ok_or_else(|| StorageError::state("recording fingerprint grammar"))?;
        if prefix.is_empty()
            || prefix.starts_with('0')
            || !prefix.bytes().all(|b| b.is_ascii_digit())
            || digest.len() != 32
            || !digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(StorageError::state("recording fingerprint grammar"));
        }
        let receipt = prefix
            .parse::<i64>()
            .map_err(|e| StorageError::caused("recording fingerprint witness", e))?;
        if self.recording_fingerprint(receipt, max, work).await? != fingerprint {
            return Err(StorageError::state("recording fingerprint checksum"));
        }
        Ok(receipt)
    }

    /// Write the `tagxref` and `leaf` rows of a new check-in W of a private branch.
    ///
    /// The first W of a branch gets the rows of its three T cards, each with the W as
    /// source and origin, as Fossil's crosslink writes them. A later W inherits
    /// `branch` and `sym-NAME` from its first parent, as Fossil's `tag_propagate` gives
    /// them: no source, and the origin and date of the first W of the branch. The W
    /// before it on its branch is then no longer a leaf.
    /// # Arguments
    /// * `named` - The branch of the W.
    /// * `previous` - The RID of its first parent.
    /// * `rid` - The RID of the W.
    /// * `julian` - Its date.
    /// * `work` - The operation ledger.
    /// # Returns
    /// Success after the rows.
    /// # Errors
    /// Refuses a missing tag or inherited row, and SQL failures.
    async fn project_branch_tags(
        &mut self,
        named: BranchParent<'_>,
        previous: i64,
        rid: i64,
        julian: f64,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        let sym = format!("sym-{}", named.name);
        if named.start {
            self.recording_execute(
                "INSERT OR IGNORE INTO tag(tagname) VALUES(?1)",
                vec![Value::Text(sym.clone())],
                work,
            )
            .await?;
            let tag = bounded_scalar(
                self,
                "SELECT tagid FROM tag WHERE tagname=?1",
                vec![Value::Text(sym)],
                work,
            )
            .await?;
            let cancel = named
                .cancel
                .ok_or(StorageError::state("recording private branch cancel"))?;
            let cancel = bounded_scalar(
                self,
                "SELECT tagid FROM tag WHERE tagname=?1",
                vec![Value::Text(format!("sym-{cancel}"))],
                work,
            )
            .await?;
            for (id, type_, value) in [
                (8, 2, Value::Text(named.name.to_owned())),
                (cancel, 0, Value::Null),
                (tag, 2, Value::Null),
            ] {
                self.recording_execute("INSERT INTO tagxref(tagid,tagtype,srcid,origid,value,mtime,rid) VALUES(?1,?2,?3,?3,?4,?5,?3)",vec![Value::Integer(id),Value::Integer(type_),Value::Integer(rid),value,Value::Real(julian)],work).await?;
            }
        } else {
            let copied = self.recording_execute(
                "INSERT INTO tagxref(tagid,tagtype,srcid,origid,value,mtime,rid) SELECT x.tagid,2,0,x.origid,x.value,x.mtime,?2 FROM tagxref x WHERE x.rid=?1 AND x.tagtype=2 AND (x.tagid=8 OR x.tagid=(SELECT tagid FROM tag WHERE tagname=?3))",
                vec![Value::Integer(previous), Value::Integer(rid), Value::Text(sym)],
                work,
            )
            .await?;
            if copied != 2 {
                return Err(StorageError::state("recording private branch tags"));
            }
            self.recording_execute(
                "DELETE FROM leaf WHERE rid=?1",
                vec![Value::Integer(previous)],
                work,
            )
            .await?;
        }
        // The card `T +closed *` of `commit --close` gives the row of the tag `closed`,
        // with the check-in as its source and origin. A closed leaf stays a leaf.
        if named.close {
            self.recording_execute(
                "INSERT INTO tagxref(tagid,tagtype,srcid,origid,value,mtime,rid) VALUES(9,1,?1,?1,NULL,?2,?1)",
                vec![Value::Integer(rid), Value::Real(julian)],
                work,
            )
            .await?;
        }
        self.recording_execute(
            "INSERT INTO leaf(rid) VALUES(?1)",
            vec![Value::Integer(rid)],
            work,
        )
        .await?;
        Ok(())
    }

    /// Install the exact native crosslinks for a newly inserted full manifest.
    ///
    /// A check-in of `trunk` gets one `plink` row, the `mlink` rows against its parent
    /// and the two tags that it inherits from the root, as Fossil's crosslink gives a
    /// trunk child. A check-in of another branch gets one `plink` row, the `mlink` rows
    /// of [`super::history_proof::expected_links`] and the tags of its branch.
    /// # Arguments
    /// * `parents` - The parents of the new check-in, from the authenticated history.
    /// * `projection` - Newly inserted manifest identity, its parse, which this method
    ///   takes and frees before the event row, and the complete file tree.
    /// * `limits` - Finite native/parser bounds.
    /// * `work` - Borrowed cumulative operation budget.
    /// # Returns
    /// Success after parent/file links, the removal links of the files that the
    /// manifest leaves out, the tag rows, the event and the leaf effects.
    /// # Errors
    /// Rejects an oversized tree before retention or writes, then rejects
    /// malformed canonical input, impossible prior state, other bounds or SQL errors.
    pub(super) async fn project_recording(
        &mut self,
        parents: Parents<'_>,
        projection: ProjectionInput<'_>,
        limits: AdmissionLimits,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        let ProjectionInput {
            rid,
            artifact,
            files,
        } = projection;
        // Reject an oversized complete tree before retention or projection writes.
        if files.len() > limits.parser.entries {
            return Err(StorageError::state("recording projection entry limit"));
        }
        charge_manifest_retention(artifact.raw(), work)?;
        let julian = artifact
            .date()
            .ok_or_else(|| StorageError::state("recording projection date"))?;
        // The cards `T +sym-NAME *` of `commit --tag`, which give their rows after the
        // rows of the branch.
        let tags = plain_tags(&artifact);
        let code = code_cards(&artifact);
        // Keep only the U and C cards, without a copy, and free the manifest, so the
        // event row holds the one copy of a long comment.
        let (actor, comment) = artifact.into_user_and_comment();
        let previous = parents.primary;
        let root = parents.root;
        // A check-in of Gossil has one parent, and a W is on a private branch.
        ensure(
            parents.included.is_none() && (!parents.private || parents.branch.is_some()),
            EXACT_PARENTS,
        )?;
        // Fossil's crosslink copies each propagating tag of the primary parent to the
        // child. This build writes only the tags of the branch, so it refuses a parent
        // with another propagating tag, which stock Fossil can add, before any write.
        let carried = bounded_rows(
            self,
            "SELECT CAST(t.tagname AS BLOB) FROM tagxref x JOIN tag t ON t.tagid=x.tagid WHERE x.rid=?1 AND x.tagtype=2 AND t.tagname<>'branch' AND t.tagname<>'sym-'||coalesce((SELECT b.value FROM tagxref b JOIN tag bt ON bt.tagid=b.tagid AND bt.tagname='branch' WHERE b.rid=?1 AND b.tagtype>0),'') ORDER BY t.tagname LIMIT 1",
            vec![Value::Integer(previous.rid)],
            1,
            limits.parser.input_bytes,
            work,
        )
        .await?;
        if let Some(row) = carried.first() {
            let [name] = columns(row, "recording propagating tag shape")?;
            let name = text_value(name, "recording propagating tag shape")?;
            return Err(StorageError::unsupported(format!(
                "gossil: the parent check-in {} carries the propagating tag {name:?}, which this build cannot carry to a new check-in",
                previous.hash
            )));
        }
        self.recording_execute(
            "INSERT INTO plink(pid,cid,isprim,mtime,baseid) VALUES(?1,?2,1,?3,NULL)",
            vec![
                Value::Integer(previous.rid),
                Value::Integer(rid),
                Value::Real(julian),
            ],
            work,
        )
        .await?;
        let commit = RecordedCommit {
            rid,
            hash: String::new(),
            date: Vec::new(),
            julian,
            receipt: 0,
            files: files.to_vec(),
            parents: Vec::new(),
        };
        work.charge_decoded(files.len().checked_mul(256).ok_or(StorageError::state(
            "recording projection capacity overflow",
        ))?)?;
        // Fossil gives each new name its ID in path order, as the files of the new
        // check-in come.
        for file in files {
            self.recording_execute(
                "INSERT OR IGNORE INTO filename(name) VALUES(?1)",
                vec![Value::Text(file.path.clone())],
                work,
            )
            .await?;
        }
        let links = super::history_proof::expected_links(&commit, previous, None, &[], 0);
        for link in &links {
            let fnid = bounded_scalar(
                self,
                "SELECT fnid FROM filename WHERE name=?1",
                vec![Value::Text(link.path.to_owned())],
                work,
            )
            .await?;
            let [mid, fid, pmid, pid, pfnid, mperm] = link.values;
            self.recording_execute(
                "INSERT INTO mlink(mid,fid,pmid,pid,fnid,pfnid,mperm,isaux) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                vec![
                    Value::Integer(mid),
                    Value::Integer(fid),
                    Value::Integer(pmid),
                    Value::Integer(pid),
                    Value::Integer(fnid),
                    Value::Integer(pfnid),
                    Value::Integer(mperm),
                    Value::Integer(link.isaux),
                ],
                work,
            )
            .await?;
            // Native commit queues changed file identities even when a complete
            // existing blob is reused; classification and rcvid remain untouched.
            if link.isaux == 0 && fid != 0 {
                self.recording_execute(
                    "INSERT OR IGNORE INTO unsent(rid) VALUES(?1)",
                    vec![Value::Integer(fid)],
                    work,
                )
                .await?;
            }
        }
        let actor = actor.ok_or_else(|| StorageError::state("recording projection actor"))?;
        let comment = comment.ok_or_else(|| StorageError::state("recording projection comment"))?;
        let actor = String::from_utf8(actor.bytes)
            .map_err(|e| StorageError::caused("recording actor UTF-8", e))?;
        let comment = String::from_utf8(comment.bytes)
            .map_err(|e| StorageError::caused("recording comment UTF-8", e))?;
        self.recording_execute(
            "INSERT INTO event(type,mtime,objid,user,comment,omtime) VALUES('ci',?1,?2,?3,?4,?1)",
            vec![
                Value::Real(julian),
                Value::Integer(rid),
                Value::Text(actor),
                Value::Text(comment),
            ],
            work,
        )
        .await?;
        if let Some(named) = parents.branch {
            self.project_branch_tags(named, previous.rid, rid, julian, work)
                .await?;
            return self
                .project_plain_tags(rid, julian, (&code, &tags), work)
                .await;
        }
        // Fossil's crosslink gives a trunk child with no T card the two tags of the
        // root, inherited: no source, the root as origin and the date of the root.
        for (id, value) in [(8, Value::Text("trunk".into())), (12, Value::Null)] {
            self.recording_execute("INSERT INTO tagxref(tagid,tagtype,srcid,origid,value,mtime,rid) VALUES(?1,2,0,?2,?3,?4,?5)",vec![Value::Integer(id),Value::Integer(root.rid),value,Value::Real(root.julian),Value::Integer(rid)],work).await?;
        }
        // The new check-in follows its parent on its branch, so the parent, the root
        // or the tip of `trunk`, is no longer a leaf.
        self.recording_execute(
            "DELETE FROM leaf WHERE rid=?1",
            vec![Value::Integer(previous.rid)],
            work,
        )
        .await?;
        self.recording_execute(
            "INSERT INTO leaf(rid) VALUES(?1)",
            vec![Value::Integer(rid)],
            work,
        )
        .await?;
        self.project_plain_tags(rid, julian, (&code, &tags), work)
            .await
    }

    /// Write the `tag` and `tagxref` rows of the code card and the cards `T +sym-NAME *`
    /// of a new check-in, as Fossil's crosslink writes them. Each row has the check-in as
    /// source and origin, type 1, the date of the check-in, and no value but the hash or
    /// the Git commit of a code card.
    /// # Arguments
    /// * `rid` - The RID of the check-in.
    /// * `julian` - Its date.
    /// * `cards` - The code cards, and the names of the tags, sorted.
    /// * `work` - The operation ledger.
    /// # Returns
    /// Success after the rows.
    /// # Errors
    /// Refuses SQL failures.
    async fn project_plain_tags(
        &mut self,
        rid: i64,
        julian: f64,
        cards: (&[(super::recording_manifest::CardKind, String)], &[String]),
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        let (code, tags) = cards;
        // The code card of a C comes before the tags in the manifest, so its tag takes
        // its ID first, as Fossil's crosslink reads the T cards in order. Its row holds
        // the hash or the Git commit as its value.
        for (kind, value) in code {
            let tagname = kind.tag();
            self.recording_execute(
                "INSERT OR IGNORE INTO tag(tagname) VALUES(?1)",
                vec![Value::Text(tagname.into())],
                work,
            )
            .await?;
            self.recording_execute(
                "INSERT INTO tagxref(tagid,tagtype,srcid,origid,value,mtime,rid) SELECT tagid,1,?1,?1,?4,?2,?1 FROM tag WHERE tagname=?3",
                vec![Value::Integer(rid), Value::Real(julian), Value::Text(tagname.into()), Value::Text(value.clone())],
                work,
            )
            .await?;
        }
        for tag in tags {
            let tagname = format!("sym-{tag}");
            self.recording_execute(
                "INSERT OR IGNORE INTO tag(tagname) VALUES(?1)",
                vec![Value::Text(tagname.clone())],
                work,
            )
            .await?;
            self.recording_execute(
                "INSERT INTO tagxref(tagid,tagtype,srcid,origid,value,mtime,rid) SELECT tagid,1,?1,?1,NULL,?2,?1 FROM tag WHERE tagname=?3",
                vec![Value::Integer(rid), Value::Real(julian), Value::Text(tagname)],
                work,
            )
            .await?;
        }
        Ok(())
    }
}

/// Give the mode of a file of a manifest from the permissions of its F card.
/// # Arguments
/// * `permissions` - The permissions, `x`, `l` or none.
/// * `path` - The path, which a refusal names.
/// # Returns
/// 0 for a plain file and 1 for an executable one.
/// # Errors
/// Refuses a symlink as unsupported, and each other permission.
pub(super) fn file_mode(permissions: Option<&[u8]>, path: &str) -> Result<i64, StorageError> {
    match permissions {
        None => Ok(0),
        Some(b"x") => Ok(1),
        // Fossil writes `w` for a plain file when the card also names a prior name.
        Some(b"w") => Ok(0),
        Some(b"l") => Err(StorageError::unsupported(format!(
            "the version holds the symlink {path:?}, and Gossil does not support symlinks"
        ))),
        _ => Err(StorageError::state("recording file mode")),
    }
}

/// Read the origin and the date of the first row of a query of `branch` rows.
/// # Arguments
/// * `rows` - The rows: the origin RID and the date.
/// # Returns
/// The origin and the date, or `None` when there is no such row.
fn origin_of(rows: &[Vec<Value>]) -> Option<(i64, f64)> {
    match rows.first().map(Vec::as_slice) {
        Some([Value::Integer(origin), Value::Real(date)]) => Some((*origin, *date)),
        _ => None,
    }
}

#[cfg(test)]
/// Check exact provider scalars and the historical fingerprint algorithm.
mod controls {
    use super::*;
    use crate::storage::{InitializeOptions, Limits, LocalOwnerRepository};

    /// Only a private check-in on the branch of a compartment, a C, may hold a captured
    /// path. A check-in W of a private branch, a public check-in S, a public check-in on
    /// a branch named as a compartment branch and a check-in with no branch may not.
    /// # Panics
    /// Panics if the rule judges a check-in wrongly.
    #[test]
    fn only_a_check_in_of_a_compartment_holds_a_captured_path() {
        assert!(may_hold_captures(
            true,
            Some(b"gossil-compartment/0123abcd")
        ));
        for (private, branch) in [
            (true, Some(&b"notes"[..])),
            (true, Some(&b"gossil-private/x"[..])),
            (false, Some(&b"trunk"[..])),
            (false, Some(&b"gossil-compartment/0123abcd"[..])),
            (true, Some(&b"gossil-compartment/"[..])),
            (true, None),
        ] {
            assert!(!may_hold_captures(private, branch), "{private} {branch:?}");
        }
    }

    /// The origin of a branch row is its RID and its date, and a query with no row
    /// gives none.
    #[test]
    fn the_origin_of_a_branch_row() {
        assert_eq!(
            origin_of(&[vec![Value::Integer(3), Value::Real(1.5)]]),
            Some((3, 1.5))
        );
        assert_eq!(origin_of(&[]), None);
    }

    /// A check-in of stock Fossil is read when it has only the cards of `fossil commit`
    /// on a shared branch, and each other card is refused by name with the recovery.
    /// A stored date of stock Fossil matches its D card only within a millisecond.
    /// # Panics
    /// Panics if the check admits a refused card or refuses an admitted one.
    #[tokio::test]
    async fn the_cards_of_a_stock_check_in() {
        struct Dates;
        impl crate::artifact::DateProvider for Dates {
            async fn julianday(
                &self,
                date: Option<&[u8]>,
            ) -> Result<Option<f64>, crate::artifact::DateProviderError> {
                Ok(date.map(|_| 2_461_000.5))
            }
        }
        let (a, b, f) = ("a".repeat(64), "b".repeat(64), "f".repeat(64));
        let signed = |text: String| {
            let mut input = text.into_bytes();
            let checksum = crate::artifact_checksum::md5(&input);
            input.extend_from_slice(
                format!("Z {}\n", crate::content_hash::hex(&checksum)).as_bytes(),
            );
            input
        };
        let manifest =
            |cards: &str| signed(format!("C x\nD 2026-11-20T00:00:00.000\n{cards}U bob\n"));
        let admitted = [
            format!("F a.txt {f}\nP {a}\nR 0123456789abcdef0123456789abcdef\n"),
            format!("F a.txt {f}\nP {a} {b}\n"),
            format!("F b.txt {f} w a.txt\nP {a}\n"),
            format!("F a.txt {f}\nP {a}\nQ +{b}\n"),
            format!("P {a}\nT *branch * feat\nT *sym-feat *\nT -sym-trunk *\nT -sym-v1 *\n"),
            format!("P {a}\nT +closed *\nT +sym-v2 *\n"),
        ];
        for cards in &admitted {
            let artifact =
                crate::artifact::parse_artifact(&manifest(cards), bounds().parser, &Dates)
                    .await
                    .unwrap();
            check_foreign_manifest(&artifact, &a).unwrap();
        }
        let delta = signed(format!(
            "B {b}\nC x\nD 2026-11-20T00:00:00.000\nP {a}\nU bob\n"
        ));
        let control = signed(format!("D 2026-11-20T00:00:00.000\nT +closed {a}\nU bob\n"));
        for (input, named) in [
            (delta, "is a delta manifest with a B card"),
            (control, "the public control artifact"),
        ] {
            let artifact = crate::artifact::parse_artifact(&input, bounds().parser, &Dates)
                .await
                .unwrap();
            let message = check_foreign_manifest(&artifact, &a).unwrap_err().operation;
            assert!(message.contains(named), "{message}");
        }
        for (cards, named) in [
            (
                format!("F b.txt {f} w a.txt\nP {a} {b}\n"),
                "is a merge that renames a file",
            ),
            (format!("N text/plain\nP {a}\n"), "has an N card"),
            (
                format!(
                    "P {a}\nT *branch * gossil-private/x\nT *sym-gossil-private/x *\nT -sym-trunk *\n"
                ),
                "starts a branch whose name starts with gossil-private/",
            ),
            (
                format!("P {a}\nT +bgcolor * red\n"),
                "has the card T +bgcolor",
            ),
            (
                format!("P {a}\nT *sym-spread *\n"),
                "has the card T *sym-spread",
            ),
        ] {
            let artifact =
                crate::artifact::parse_artifact(&manifest(&cards), bounds().parser, &Dates)
                    .await
                    .unwrap();
            let message = check_foreign_manifest(&artifact, &a).unwrap_err().operation;
            assert!(message.contains(named), "{message}");
            assert!(message.contains("(by bob, "), "{message}");
            assert!(message.contains("fossil purge"), "{message}");
        }
        assert!(near_date(&Value::Real(2_461_000.5 + 5.0e-9), 2_461_000.5));
        assert!(!near_date(&Value::Real(2_461_000.5 + 2.0e-8), 2_461_000.5));
        // SQLite stores a date of noon UTC, a whole Julian day, as an integer.
        assert!(near_date(&Value::Integer(2_461_000), 2_461_000.0));
        assert!(!near_date(&Value::Integer(2_461_000), 2_461_000.5));
        assert!(!near_date(&Value::Text("2461000".to_owned()), 2_461_000.0));
    }

    /// The walk helpers refuse a repeated check-in and a merge on trunk. A manifest gives its parents only when it has one or two, each a
    /// lowercase hash.
    /// # Panics
    /// Panics if a helper admits a refused shape or refuses an admitted one.
    #[tokio::test]
    async fn the_walk_helpers_refuse_each_broken_shape() {
        let refuses = |result: Result<(), StorageError>, message: &str| {
            assert_eq!(result.unwrap_err().operation, message);
        };
        let mut seen = BTreeSet::new();
        first_visit(&mut seen, "a", "root").unwrap();
        let line = "recording checkout head is not a check-in of the history";
        let head = "a".to_owned();
        let other = "b".to_owned();
        current_on_line(true, Some(&head), &seen).unwrap();
        current_on_line(true, None, &seen).unwrap();
        current_on_line(false, Some(&other), &seen).unwrap();
        refuses(current_on_line(true, Some(&other), &seen), line);
        walk_fits_counters((true, 2), (2, 3, 2), true).unwrap();
        walk_fits_counters((true, 0), (0, 0, 0), true).unwrap();
        walk_fits_counters((false, 1), (3, 1, 3), false).unwrap();
        refuses(walk_fits_counters((true, 0), (1, 2, 1), false), MISMATCH);
        refuses(walk_fits_counters((false, 1), (3, 1, 3), true), MISMATCH);
        // A second checkout with generation 0 beside a history of another checkout.
        walk_fits_counters((true, 2), (2, 0, 0), true).unwrap();
        refuses(
            first_visit(&mut seen, "a", "root"),
            "recording history cycle",
        );
        refuses(
            first_visit(&mut seen, "root", "root"),
            "recording history cycle",
        );
        let hashes = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        assert_eq!(shared_parent(&hashes(&["p"])).unwrap(), "p");
        for parents in [&[][..], &["p", "q"]] {
            refuses(shared_parent(&hashes(parents)).map(|_| ()), EXACT_PARENTS);
        }
        struct Dates;
        impl crate::artifact::DateProvider for Dates {
            async fn julianday(
                &self,
                date: Option<&[u8]>,
            ) -> Result<Option<f64>, crate::artifact::DateProviderError> {
                Ok(date.map(|_| 2_461_000.5))
            }
        }
        let parse = |parents: &str| {
            let mut input = format!("C x\nD 2026-11-20T00:00:00.000\n{parents}U u\n").into_bytes();
            let checksum = crate::artifact_checksum::md5(&input);
            input.extend_from_slice(
                format!("Z {}\n", crate::content_hash::hex(&checksum)).as_bytes(),
            );
            input
        };
        let (a, b, c) = ("a".repeat(64), "b".repeat(40), "c".repeat(64));
        for (parents, admitted) in [
            (format!("P {a}\n"), Some(vec![a.clone()])),
            (format!("P {a} {b}\n"), Some(vec![a.clone(), b.clone()])),
            (String::new(), None),
            (format!("P {a} {b} {c}\n"), None),
            (format!("P {}\n", "A".repeat(64)), None),
        ] {
            let artifact =
                crate::artifact::parse_artifact(&parse(&parents), bounds().parser, &Dates)
                    .await
                    .unwrap();
            match admitted {
                Some(expected) => assert_eq!(manifest_parents(&artifact).unwrap(), expected),
                None => refuses(manifest_parents(&artifact).map(|_| ()), EXACT_PARENTS),
            }
        }
    }

    /// A check-in of Gossil has one parent, and a later receipt and a later date than
    /// that parent.
    /// Only the first check-in of a branch may keep the tree of its parent, and a
    /// private check-in is on a private branch.
    /// # Panics
    /// Panics if a rule refuses an allowed check-in or admits a refused one.
    #[test]
    fn a_check_in_has_one_parent_and_follows_it() {
        let file = |path: &str, rid| RecordedFile {
            path: path.into(),
            hash: format!("{rid:064x}"),
            rid,
            mode: 0,
        };
        let commit =
            |rid: i64, receipt, julian, files, parents: &[&RecordedCommit]| RecordedCommit {
                rid,
                hash: format!("{rid:064x}"),
                date: vec![],
                julian,
                receipt,
                files,
                parents: parents.iter().map(|parent| parent.hash.clone()).collect(),
            };
        /// Check one check-in, and give its refusal.
        /// # Arguments
        /// * `walked` - The check-in.
        /// * `parents` - Its parents.
        /// # Returns
        /// The refusal. A check-in that passes each rule of the parents reaches the
        /// build of its manifest, which refuses it for its missing U card.
        fn check(walked: RecordedCommit, parents: Parents<'_>) -> String {
            let walked = WalkedCommit {
                commit: walked,
                private: parents.private,
                user: None,
                comment: None,
                receipts: Vec::new(),
                branch: parents.branch.is_some(),
                start: None,
                close: false,
                tags: Vec::new(),
                code: Vec::new(),
                fossil_rules: false,
                renames: Vec::new(),
                cherrypicks: Vec::new(),
            };
            check_recorded_commit(
                (&walked, 0),
                parents,
                &mut Budget::new(bounds().content).unwrap(),
                bounds().parser.input_bytes,
            )
            .unwrap_err()
            .operation
        }
        const PASSES: &str = "recording actor missing";
        const RECEIPT: &str = "recording exact receipt sequence";
        const DATE: &str = "recording SQL parent date ordering";
        let root = commit(1, 1, 1.0, vec![], &[]);
        let parent = commit(2, 5, 2.0, vec![file("s", 20)], &[&root]);
        let trunk = |included| Parents {
            root: &root,
            primary: &parent,
            included,
            private: false,
            branch: None,
        };
        let changed = |receipt, julian| commit(3, receipt, julian, vec![file("s", 21)], &[&parent]);
        assert_eq!(check(changed(6, 3.0), trunk(None)), PASSES);
        assert_eq!(check(changed(5, 3.0), trunk(None)), RECEIPT);
        assert_eq!(check(changed(6, 2.0), trunk(None)), DATE);
        // A second parent is a merge, which Gossil never writes.
        assert_eq!(check(changed(6, 3.0), trunk(Some(&root))), EXACT_PARENTS);
        // The same tree is no change, except on the first check-in of a branch.
        let same = commit(3, 6, 3.0, vec![file("s", 20)], &[&parent]);
        assert_eq!(
            check(same.clone(), trunk(None)),
            "recording unchanged historical commit unsupported"
        );
        let start = BranchParent {
            name: "feature",
            cancel: Some("trunk"),
            start: true,
            origin: (0, 0.0),
            close: false,
            extra: &[],
        };
        let branch = |private, branch| Parents {
            root: &root,
            primary: &parent,
            included: None,
            private,
            branch,
        };
        assert_eq!(check(same.clone(), branch(true, Some(start))), PASSES);
        assert_eq!(check(same, branch(false, Some(start))), PASSES);
        // A private check-in is on a private branch.
        assert_eq!(check(changed(6, 3.0), branch(true, None)), EXACT_PARENTS);
    }

    /// Refuse a manifest length whose parser charge cannot be counted, before any charge.
    /// # Arguments
    /// No arguments.
    /// # Returns
    /// Nothing.
    /// # Errors
    /// Panics when an overflow is admitted or charged.
    #[test]
    fn a_parse_charge_that_overflows_is_refused() {
        let b = bounds();
        let parse = ParseWork::new(crate::artifact::ParseLimits {
            owned_bytes: usize::MAX,
            ..b.parser
        })
        .unwrap();
        let mut work = Budget::new(b.content).unwrap();
        let error = charge_recording_parse(usize::MAX, &parse, &mut work).unwrap_err();
        assert_eq!(error.operation, "recording parser capacity overflow");
        let error = charge_recording_parse(usize::MAX / 64 - 100, &parse, &mut work).unwrap_err();
        assert_eq!(error.operation, "recording parser charge overflow");
        // A refused overflow charges nothing.
        assert_eq!(work.decoded(), 0);
        // 16 bytes give an owned ceiling of 16 * 64 + 4096 bytes, and the charge adds
        // the bytes and 256.
        let ceilings = charge_recording_parse(16, &parse, &mut work).unwrap();
        let fields = |limits: crate::artifact::ParseLimits| {
            (
                limits.input_bytes,
                limits.cards,
                limits.owned_bytes,
                limits.entries,
            )
        };
        let remaining = parse.remaining;
        assert_eq!(
            fields(ceilings),
            (
                remaining.input_bytes,
                remaining.cards,
                5120,
                remaining.entries
            )
        );
        assert_eq!(work.decoded(), 16 + 5120 + 256);
    }

    /// Supply finite native and parser bounds for decoder and real-provider controls.
    /// # Arguments
    /// No arguments.
    /// # Returns
    /// The same generous limits used by the recorded-history fixture.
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

    /// Initialize an actual native repository for private-boundary controls.
    /// # Arguments
    /// * `path` - Disposable fixture database retained by the test.
    /// # Returns
    /// Initialized authenticated owner with no checkout or private history.
    /// # Panics
    /// Panics if fixture initialization fails.
    async fn initialized(path: &std::path::Path) -> LocalOwnerRepository {
        let b = bounds();
        LocalOwnerRepository::initialize(
            path,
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
        .unwrap()
    }

    /// Assert a precise refusal without requiring successful facts to implement Debug.
    /// # Arguments
    /// * `result` - Actual private validation outcome.
    /// * `operation` - Independently specified failure cause.
    /// # Returns
    /// Unit after exact error comparison.
    /// # Panics
    /// Panics on success or a different failure cause.
    fn refuses<T>(result: Result<T, StorageError>, operation: &str) {
        assert_eq!(result.err().expect("required refusal").operation, operation);
    }

    /// Read every table inside the existing fixture transaction without changing it.
    /// # Arguments
    /// * `tx` - Reserved real native fixture transaction.
    /// # Returns
    /// Complete deterministically sorted table values.
    /// # Panics
    /// Panics on an invalid fixture identifier or provider failure.
    async fn snapshot_tables(tx: &mut WriteTransaction<'_>) -> Vec<(String, Vec<Vec<Value>>)> {
        let names = tx
            .query("SELECT name FROM sqlite_schema WHERE type='table' ORDER BY name")
            .await
            .unwrap();
        let mut snapshot = Vec::new();
        for row in names {
            assert_eq!(row.len(), 1);
            let name = row[0].as_text().expect("native table name");
            assert!(name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'));
            let mut values = tx.query(&format!("SELECT * FROM {name}")).await.unwrap();
            values.sort_by_key(|row| format!("{row:?}"));
            snapshot.push((name.clone(), values));
        }
        snapshot
    }

    #[tokio::test]
    /// Exact scalar queries reject actual native shape/type errors and retain prior debit.
    /// # Arguments
    /// No arguments.
    /// # Returns
    /// Unit after literal SQL controls, failure latching and all-table preservation.
    /// # Panics
    /// Panics on coercion, ignored cardinality, reset work or persistent mutation.
    async fn bounded_scalar_requires_one_native_integer() {
        let temp = tempfile::tempdir().unwrap();
        let mut owner = initialized(&temp.path().join("repo")).await;
        let b = bounds();
        let mut tx = owner.store.begin_write().await.unwrap();
        let before = snapshot_tables(&mut tx).await;
        let mut work = Budget::new(b.content).unwrap();
        assert_eq!(
            bounded_scalar(&mut tx, "SELECT 7", vec![], &mut work)
                .await
                .unwrap(),
            7
        );
        for (sql, expected) in [
            ("SELECT NULL", "recording scalar type"),
            ("SELECT '7'", "recording scalar type"),
            ("SELECT 7,8", "recording scalar type"),
            ("SELECT 7 WHERE 0", "recording scalar cardinality"),
            ("SELECT 7 UNION ALL SELECT 8", "recording SQL count limit"),
            ("SELECT zeroblob(65)", "recording SQL width limit"),
        ] {
            refuses(
                bounded_scalar(&mut tx, sql, vec![], &mut work).await,
                expected,
            );
        }
        assert_eq!(snapshot_tables(&mut tx).await, before);
        let mut work = Budget::new(Limits {
            max_total_decoded_bytes: 128,
            ..b.content
        })
        .unwrap();
        work.charge_decoded(127).unwrap();
        let refusal = bounded_scalar(&mut tx, "SELECT 7", vec![], &mut work).await;
        refuses(tx.record(refusal), "total decoded content limit");
        refuses(tx.commit().await, "total decoded content limit");
        let mut tx = owner.store.begin_write().await.unwrap();
        assert_eq!(snapshot_tables(&mut tx).await, before);
        tx.rollback().await.unwrap();
    }

    #[tokio::test]
    /// A lookup by a unique key reads no row or one row in one statement, and refuses
    /// a second row, a row wider than its ceiling and an exhausted ledger.
    /// # Panics
    /// Panics if the lookup accepts a refused result or changes a table.
    async fn unique_row_reads_at_most_one_row() {
        let temp = tempfile::tempdir().unwrap();
        let mut owner = initialized(&temp.path().join("repo")).await;
        let b = bounds();
        let mut tx = owner.store.begin_write().await.unwrap();
        let before = snapshot_tables(&mut tx).await;
        let mut work = Budget::new(b.content).unwrap();
        assert_eq!(
            unique_row(&mut tx, "SELECT 7", vec![], 64, &mut work)
                .await
                .unwrap(),
            vec![vec![Value::Integer(7)]]
        );
        assert!(
            unique_row(&mut tx, "SELECT 7 WHERE 0", vec![], 64, &mut work)
                .await
                .unwrap()
                .is_empty()
        );
        for (sql, expected) in [
            ("SELECT 7 UNION ALL SELECT 8", "recording SQL count limit"),
            ("SELECT zeroblob(65)", "recording SQL width limit"),
        ] {
            refuses(
                unique_row(&mut tx, sql, vec![], 64, &mut work).await,
                expected,
            );
        }
        assert_eq!(snapshot_tables(&mut tx).await, before);
        let mut work = Budget::new(Limits {
            max_total_decoded_bytes: 128,
            ..b.content
        })
        .unwrap();
        refuses(
            unique_row(&mut tx, "SELECT 7", vec![], 64, &mut work).await,
            "total decoded content limit",
        );
        tx.rollback().await.unwrap();
    }

    #[tokio::test]
    /// Parsed file/parent facts enforce the empty-root policy without assigning authority.
    /// # Arguments
    /// No arguments.
    /// # Returns
    /// Unit after the four-case policy and cumulative manifest-retention controls.
    /// # Panics
    /// Panics on invalid authored native syntax, policy acceptance or restored allowance.
    async fn empty_root_policy_and_manifest_retention_use_real_artifacts() {
        let temp = tempfile::tempdir().unwrap();
        let mut owner = initialized(&temp.path().join("repo")).await;
        let b = bounds();
        let mut tx = owner.store.begin_write().await.unwrap();
        let before = snapshot_tables(&mut tx).await;
        let hash = crate::content_hash::hex(&crate::content_hash::sha3(b"payload", 256).unwrap());
        let parent = "1".repeat(64);
        let mut empty = Vec::new();
        for (has_file, has_parent) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut body = "C root\nD 2026-11-20T00:00:00\n".to_owned();
            if has_file {
                body.push_str(&format!("F a {hash}\n"));
            }
            if has_parent {
                body.push_str(&format!("P {parent}\n"));
            }
            body.push_str("U Owner\n");
            let checksum =
                crate::content_hash::hex(&crate::artifact_checksum::md5(body.as_bytes()));
            let bytes = format!("{body}Z {checksum}\n").into_bytes();
            let artifact = parse_recording_budgeted(
                &mut tx,
                &bytes,
                &mut ParseWork::new(b.parser).unwrap(),
                &mut Budget::new(b.content).unwrap(),
            )
            .await
            .unwrap();
            assert_eq!(artifact.files().len(), usize::from(has_file));
            assert_eq!(artifact.parents().len(), usize::from(has_parent));
            if has_file || has_parent {
                refuses(
                    require_empty_shared_root(&artifact),
                    "recording requires empty immutable S",
                );
            } else {
                require_empty_shared_root(&artifact).unwrap();
                empty = bytes;
            }
        }
        let empty_hash = crate::content_hash::hex(&crate::content_hash::sha3(&empty, 256).unwrap());
        let branch = "feature";
        let private = build_private_manifest(
            &PrivateManifestSpec {
                parents: PrivateParents::Branch {
                    first: ManifestParent {
                        hash: &empty_hash,
                        date: b"2026-11-20T00:00:00",
                    },
                    start: Some(super::super::recording_manifest::BranchStart {
                        cancel: Some("trunk"),
                    }),
                    close: false,
                },
                files: &[ManifestFile {
                    path: "a",
                    hash: &hash,
                    mode: 0,
                }],
                actor: b"Owner",
                comment: b"private",
                date: b"2026-11-20T00:00:01",
                branch,
                tags: &[],
                code: None,
            },
            &mut Budget::new(b.content).unwrap(),
            b.parser.input_bytes,
        )
        .unwrap();
        let artifact = parse_recording_budgeted(
            &mut tx,
            &private,
            &mut ParseWork::new(b.parser).unwrap(),
            &mut Budget::new(b.content).unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(artifact.files().len(), 1);
        let budget = |total| {
            Budget::new(Limits {
                max_total_decoded_bytes: total,
                ..b.content
            })
            .unwrap()
        };
        // Discover the observed two-artifact boundary instead of duplicating its debit formula.
        let threshold = (1..=4096)
            .find(|total| {
                let mut work = budget(*total);
                charge_manifest_retention(&empty, &mut work).is_ok()
                    && charge_manifest_retention(&private, &mut work).is_ok()
            })
            .expect("finite small manifest boundary");
        let mut work = budget(threshold);
        charge_manifest_retention(&empty, &mut work).unwrap();
        charge_manifest_retention(&private, &mut work).unwrap();
        refuses(work.charge_decoded(1), "total decoded content limit");
        let mut work = budget(threshold);
        work.charge_decoded(1).unwrap();
        charge_manifest_retention(&empty, &mut work).unwrap();
        refuses(
            charge_manifest_retention(&private, &mut work),
            "total decoded content limit",
        );
        let mut work = budget(threshold);
        work.charge_decoded((threshold - 1) as usize).unwrap();
        refuses(
            charge_manifest_retention(&empty, &mut work),
            "total decoded content limit",
        );
        // Prior operation work must refuse parsing before consuming parser compartments.
        // The same real private artifact parsed successfully above with sufficient work.
        let mut work = Budget::new(b.content).unwrap();
        work.charge_decoded((b.content.max_total_decoded_bytes - 1) as usize)
            .unwrap();
        let mut parse = ParseWork::new(b.parser).unwrap();
        let before_parse = parse.remaining;
        refuses(
            parse_recording_budgeted(&mut tx, &private, &mut parse, &mut work).await,
            "total decoded content limit",
        );
        assert_eq!(parse.remaining.input_bytes, before_parse.input_bytes);
        assert_eq!(parse.remaining.cards, before_parse.cards);
        assert_eq!(parse.remaining.owned_bytes, before_parse.owned_bytes);
        assert_eq!(parse.remaining.entries, before_parse.entries);
        assert_eq!(snapshot_tables(&mut tx).await, before);
        tx.rollback().await.unwrap();
    }

    #[tokio::test]
    /// The proof decodes each content row once in a walk. A later check-in that names
    /// the same file adds no decode of it, and the proof still refuses a corrupt row
    /// that every check-in names.
    /// # Panics
    /// Panics if a later check-in decodes the file again, or the corrupt row passes.
    async fn proof_decodes_each_content_once_and_still_refuses_a_corrupt_one() {
        use crate::storage::{PrivateRecordingRequest, TrackingLimits};
        const BIG: usize = 64 * 1024;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let root = std::fs::canonicalize(root).unwrap();
        let mut owner = initialized(&temp.path().join("repo")).await;
        let b = bounds();
        let tracking = TrackingLimits {
            paths: 8,
            path_bytes: 4096,
            components: 32,
            retained_bytes: 1 << 20,
            io_buffer_bytes: 1024,
        };
        // Incompressible, so that its decode costs its whole size.
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let big: Vec<u8> = (0..BIG)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state as u8
            })
            .collect();
        std::fs::write(root.join("big"), &big).unwrap();
        std::fs::write(root.join("small"), b"0").unwrap();
        let mut view = owner.register_checkout("work", &root, b).await.unwrap();
        view = owner
            .add_files("work", &["big", "small"], &view, b, tracking)
            .await
            .unwrap();
        // Run the whole proof of `verify` on the chain, and give its decoded bytes.
        async fn decoded(
            owner: &mut LocalOwnerRepository,
            b: AdmissionLimits,
        ) -> Result<u64, String> {
            let mut tx = owner.store.begin_write().await.unwrap();
            let shared = root_hash(&mut tx).await;
            let mut work = Budget::new(b.content).unwrap();
            let mut parse = ParseWork::per_artifact(b.parser).unwrap();
            let walk = tx
                .validate_recorded_history(&owner.principal, &shared, b, &mut work, &mut parse)
                .await
                .map(|_| work.decoded())
                .map_err(|error| error.operation);
            // A refused walk latches its failure, so the rollback repeats it.
            let _ = tx.rollback().await;
            walk
        }
        let mut costs = Vec::new();
        for (day, small) in [(1, b"1"), (2, b"2"), (3, b"3")] {
            std::fs::write(root.join("small"), small).unwrap();
            let date = format!("2026-11-20T00:00:0{day}");
            let outcome = owner
                .commit_private_tracked_files(
                    "work",
                    PrivateRecordingRequest {
                        clock: None,
                        hash_every_file: false,
                        expected: &view,
                        paths: &["big", "small"],
                        actor: b"Owner",
                        comment: b"c",
                        date: date.as_bytes(),
                    },
                    b,
                    tracking,
                )
                .await
                .unwrap();
            assert!(matches!(
                outcome,
                crate::storage::PrivateRecordingOutcome::Recorded { .. }
            ));
            view = owner.checkout_view("work", b).await.unwrap();
            costs.push(decoded(&mut owner, b).await.unwrap());
        }
        // Each later check-in names the same big file. A decode of it would charge at
        // least its size. Each check-in adds less, for its manifest, the small file and
        // the rows.
        for pair in costs.windows(2) {
            assert!(pair[1] - pair[0] < BIG as u64, "{costs:?}");
        }
        assert!(costs[0] > BIG as u64, "{costs:?}");
        // A corrupt big blob, which all three check-ins name, is still refused.
        let name = native_name(&big, &mut Budget::new(b.content).unwrap()).unwrap();
        let mut tx = owner.store.begin_write().await.unwrap();
        let bad = crate::compression::pack(&vec![0; BIG], -1).unwrap();
        tx.execute_bound(
            "UPDATE blob SET content=?1 WHERE uuid=?2",
            vec![Value::Blob(bad), Value::Text(name)],
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        assert_eq!(
            decoded(&mut owner, b).await,
            Err("native content hash mismatch".to_owned())
        );
    }

    /// Replace a selected fixture manifest while keeping its native projections consistent.
    /// # Arguments
    /// * `tx` - Private fixture mutation transaction, never a public producer operation.
    /// * `rid` - Actual existing selected manifest row identity.
    /// * `prior` - Exact currently selected manifest hash.
    /// * `name` - Independently computed replacement native hash.
    /// * `size` - Actual replacement decoded length.
    /// * `packed` - Replacement full native envelope, or the exact original envelope on restore.
    /// * `day` - Native Julian day matching the replacement manifest's D card.
    /// # Returns
    /// Unit after all manifest selection and time projections change exactly once.
    /// # Panics
    /// Panics if any expected fixture row is missing, ambiguous or rejected by native SQL.
    async fn rewrite_replay_fixture(
        tx: &mut WriteTransaction<'_>,
        rid: i64,
        prior: &str,
        name: &str,
        size: i64,
        packed: &[u8],
        day: f64,
    ) {
        for (sql, args, count) in [
            (
                "UPDATE blob SET uuid=?1,size=?2,content=?3 WHERE rid=?4 AND uuid=?5",
                vec![
                    Value::Text(name.into()),
                    Value::Integer(size),
                    Value::Blob(packed.to_vec()),
                    Value::Integer(rid),
                    Value::Text(prior.into()),
                ],
                1,
            ),
            (
                "UPDATE g_checkout SET head=?1 WHERE checkout_id='work' AND head=?2",
                vec![Value::Text(name.into()), Value::Text(prior.into())],
                1,
            ),
            (
                "UPDATE g_vvar SET value=?1 WHERE checkout_id='work' AND name='checkout-hash' AND value=?2",
                vec![Value::Text(name.into()), Value::Text(prior.into())],
                1,
            ),
            (
                "UPDATE event SET mtime=?1,omtime=?1 WHERE objid=?2",
                vec![Value::Real(day), Value::Integer(rid)],
                1,
            ),
            (
                "UPDATE plink SET mtime=?1 WHERE cid=?2",
                vec![Value::Real(day), Value::Integer(rid)],
                1,
            ),
            (
                "UPDATE tagxref SET mtime=?1 WHERE srcid=?2",
                vec![Value::Real(day), Value::Integer(rid)],
                3,
            ),
        ] {
            assert_eq!(tx.execute_bound(sql, args).await.unwrap(), count);
        }
    }

    /// Read the hash of the shared root, the empty check-in of RID 1.
    /// # Arguments
    /// * `tx` - The transaction.
    /// # Returns
    /// The hash of the root.
    /// # Panics
    /// Panics if the root is missing.
    async fn root_hash(tx: &mut WriteTransaction<'_>) -> String {
        let rows = tx.query("SELECT uuid FROM blob WHERE rid=1").await.unwrap();
        let hash = rows.first().and_then(|row| row.first());
        text_value(hash.unwrap_or(&Value::Null), "root hash").unwrap()
    }

    /// Run one independent replay trial and verify its complete fixture remains unchanged.
    /// # Arguments
    /// * `owner` - Retained fixture owner; this private control does not reuse its admission proof.
    /// * `decoded` - Fresh trial's finite cumulative decoded allowance.
    /// * `snapshot` - Complete intentionally chronology-invalid fixture table values.
    /// # Returns
    /// True only when replay reaches the exact chronology refusal after its reservation.
    /// # Panics
    /// Panics on any other failure, accepted history or persistent fixture mutation.
    async fn replay_reaches_date_guard(
        owner: &mut LocalOwnerRepository,
        decoded: u64,
        snapshot: &[(String, Vec<Vec<Value>>)],
    ) -> bool {
        let b = bounds();
        let limits = AdmissionLimits {
            content: Limits {
                max_total_decoded_bytes: decoded,
                ..b.content
            },
            ..b
        };
        let mut tx = owner.store.begin_write().await.unwrap();
        let shared = root_hash(&mut tx).await;
        let mut work = Budget::new(limits.content).unwrap();
        let mut parse = ParseWork::new(limits.parser).unwrap();
        let result = tx
            .validate_recorded_history(&owner.principal, &shared, limits, &mut work, &mut parse)
            .await;
        let error = tx
            .record(result)
            .err()
            .expect("chronology-invalid replay must refuse");
        assert!(
            matches!(
                error.operation.as_str(),
                "total decoded content limit" | "recording SQL parent date ordering"
            ),
            "unexpected replay guard: {}",
            error.operation
        );
        let rollback = tx.rollback().await.unwrap_err();
        assert_eq!(rollback.operation, error.operation);
        assert!(rollback.cleanup.is_none());
        // The failed operation is latched; inspect only after successful cleanup.
        let mut tx = owner.store.begin_write().await.unwrap();
        assert_eq!(snapshot_tables(&mut tx).await.as_slice(), snapshot);
        tx.rollback().await.unwrap();
        error.operation == "recording SQL parent date ordering"
    }

    #[tokio::test]
    /// Real replay reaches its reservation boundary without copying its debit expression.
    /// # Arguments
    /// No arguments.
    /// # Returns
    /// Unit after the adjacent budget/date outcomes and exact original fixture restoration.
    /// # Panics
    /// Panics on invalid native fixture syntax, a different guard, mutation or failed reopen.
    async fn replay_reservation_precedes_chronology_without_resetting_work() {
        use crate::storage::{PrivateRecordingRequest, TrackingLimits};
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        let root = temp.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let root = std::fs::canonicalize(root).unwrap();
        std::fs::write(root.join("a"), b"payload").unwrap();
        let mode = std::fs::metadata(root.join("a"))
            .unwrap()
            .permissions()
            .mode();
        let b = bounds();
        let tracking = TrackingLimits {
            paths: 8,
            path_bytes: 4096,
            components: 32,
            retained_bytes: 1 << 20,
            io_buffer_bytes: 1024,
        };
        let mut owner = initialized(&repo).await;
        let view = owner.register_checkout("work", &root, b).await.unwrap();
        let view = owner
            .add_files("work", &["a"], &view, b, tracking)
            .await
            .unwrap();
        // The first check-in of a private branch, whose T cards give it three tag rows.
        owner
            .commit_with_options(
                "work",
                PrivateRecordingRequest {
                    clock: None,
                    hash_every_file: false,
                    expected: &view,
                    paths: &["a"],
                    actor: b"Owner",
                    comment: b"replay",
                    date: b"2026-11-20T00:00:01",
                },
                crate::storage::CommitOptions {
                    branch: Some("feature"),
                    ..crate::storage::CommitOptions::default()
                },
                b,
                tracking,
            )
            .await
            .unwrap();
        let view = owner.checkout_view("work", b).await.unwrap();
        let original_name = view.head.clone();
        let mut tx = owner.store.begin_write().await.unwrap();
        let original = snapshot_tables(&mut tx).await;
        let shared = root_hash(&mut tx).await;
        let history = tx
            .validate_recorded_history(
                &owner.principal,
                &shared,
                b,
                &mut Budget::new(b.content).unwrap(),
                &mut ParseWork::new(b.parser).unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(history.commits.len(), 1);
        let selected = &history.commits[0];
        let rid = selected.rid;
        let original_day = selected.julian;
        let selected_rows = tx
            .query_bound(
                "SELECT size,content FROM blob WHERE rid=?1",
                vec![Value::Integer(rid)],
            )
            .await
            .unwrap();
        assert_eq!(selected_rows.len(), 1);
        assert_eq!(selected_rows[0].len(), 2);
        let original_size = *selected_rows[0][0]
            .as_integer()
            .expect("native manifest size");
        let original_packed = selected_rows[0][1]
            .as_blob()
            .expect("native manifest envelope")
            .clone();
        let (_, _, bytes) = tx
            .recorded_content(
                &owner.principal,
                &original_name,
                &mut Budget::new(b.content).unwrap(),
            )
            .await
            .unwrap();
        let text = String::from_utf8(bytes).unwrap();
        assert_eq!(
            text.lines().filter(|line| line.starts_with("D ")).count(),
            1
        );
        // A check-in is never earlier than its parent.
        let root_date = "2000-01-01T00:00:00";
        let cards: Vec<_> = text
            .lines()
            .filter(|line| !line.starts_with("Z "))
            .map(|line| {
                if line.starts_with("D ") {
                    format!("D {root_date}")
                } else {
                    line.to_owned()
                }
            })
            .collect();
        let body = format!("{}\n", cards.join("\n"));
        let checksum = crate::content_hash::hex(&crate::artifact_checksum::md5(body.as_bytes()));
        let changed = format!("{body}Z {checksum}\n").into_bytes();
        let changed_name =
            crate::content_hash::hex(&crate::content_hash::sha3(&changed, 256).unwrap());
        let artifact =
            crate::artifact::parse_artifact(&changed, b.parser, &super::super::OwnerDates(&tx))
                .await
                .unwrap();
        let early = artifact.date().unwrap();
        assert!(early < history.shared.julian);
        assert_eq!(artifact.files().len(), 1);
        let packed = crate::compression::pack(&changed, -1).unwrap();
        // Only the parent-date relationship is intentionally invalid; identities,
        // receive provenance, selection and time projections still match the artifact.
        rewrite_replay_fixture(
            &mut tx,
            rid,
            &original_name,
            &changed_name,
            changed.len() as i64,
            &packed,
            early,
        )
        .await;
        let unsupported = snapshot_tables(&mut tx).await;
        tx.commit().await.unwrap();
        let mut low = 1;
        let mut high = b.content.max_total_decoded_bytes;
        assert!(!replay_reaches_date_guard(&mut owner, low, &unsupported).await);
        assert!(replay_reaches_date_guard(&mut owner, high, &unsupported).await);
        // Each midpoint is a separate transaction and operation, never a reset ledger.
        while high - low > 1 {
            let middle = low + (high - low) / 2;
            if replay_reaches_date_guard(&mut owner, middle, &unsupported).await {
                high = middle;
            } else {
                low = middle;
            }
        }
        assert_eq!(low + 1, high);
        assert!(!replay_reaches_date_guard(&mut owner, high - 1, &unsupported).await);
        assert!(replay_reaches_date_guard(&mut owner, high, &unsupported).await);
        assert!(replay_reaches_date_guard(&mut owner, high + 1, &unsupported).await);
        let mut tx = owner.store.begin_write().await.unwrap();
        rewrite_replay_fixture(
            &mut tx,
            rid,
            &changed_name,
            &original_name,
            original_size,
            &original_packed,
            original_day,
        )
        .await;
        assert_eq!(snapshot_tables(&mut tx).await, original);
        tx.commit().await.unwrap();
        drop(owner);
        let mut reopened = LocalOwnerRepository::open(&repo, b).await.unwrap();
        assert_eq!(reopened.checkout_view("work", b).await.unwrap(), view);
        let mut tx = reopened.store.begin_write().await.unwrap();
        assert_eq!(snapshot_tables(&mut tx).await, original);
        tx.rollback().await.unwrap();
        assert_eq!(std::fs::read(root.join("a")).unwrap(), b"payload");
        assert_eq!(
            std::fs::metadata(root.join("a"))
                .unwrap()
                .permissions()
                .mode(),
            mode
        );
    }

    #[test]
    /// Complete result and aggregate decoders reject coercions and preserve exact bounds.
    /// # Arguments
    /// No arguments.
    /// # Returns
    /// Unit after cardinality, types, signed values and all three ceilings are checked.
    /// # Panics
    /// Panics if a malformed aggregate/result is accepted or the boundary is exclusive.
    fn retained_rows_and_preflight_facts_are_exact() {
        let rows = vec![vec![Value::Text("a\0b".into()), Value::Integer(9)]];
        validate_retained_rows(&rows, 1, 11).unwrap();
        refuses(
            validate_retained_rows(&rows, 0, 11),
            "recording SQL changed",
        );
        refuses(
            validate_retained_rows(&rows, 1, 10),
            "recording SQL width limit",
        );
        validate_retained_rows(&[], 0, 1).unwrap();
        let mut b = bounds();
        b.parser.entries = 2;
        b.parser.input_bytes = 3;
        b.content.max_total_decoded_bytes = 6;
        assert_eq!(
            preflight_text_total(
                &[vec![
                    Value::Integer(2),
                    Value::Integer(3),
                    Value::Integer(6)
                ]],
                b
            )
            .unwrap(),
            6
        );
        for facts in [
            [-1, 0, 0],
            [0, -1, 0],
            [0, 0, -1],
            [3, 0, 0],
            [0, 4, 0],
            [0, 0, 7],
        ] {
            refuses(
                preflight_text_total(&[facts.into_iter().map(Value::Integer).collect()], b),
                "recording text preflight limit",
            );
        }
        for rows in [vec![], vec![vec![], vec![]]] {
            refuses(
                preflight_text_total(&rows, b),
                "recording text preflight cardinality",
            );
        }
        for row in [
            vec![],
            vec![Value::Integer(0)],
            vec![Value::Integer(0), Value::Real(0.0), Value::Integer(0)],
            vec![
                Value::Integer(0),
                Value::Integer(0),
                Value::Text("0".into()),
            ],
        ] {
            refuses(
                preflight_text_total(&[row], b),
                "recording text preflight type",
            );
        }
    }

    #[test]
    /// Positive native IDs never accept SQL affinity coercion.
    /// # Arguments
    /// No arguments.
    /// # Returns
    /// Unit after exact identity controls.
    /// # Panics
    /// Panics on an accepted invalid identity or a rejected valid boundary.
    fn content_decoder_is_exact() {
        assert_eq!(
            content_identity(&[vec![Value::Integer(1), Value::Integer(1)]]).unwrap(),
            (1, 1)
        );
        for rows in [vec![], vec![vec![], vec![]]] {
            refuses(
                content_identity(&rows),
                "recording full content unavailable",
            );
        }
        for row in [
            vec![],
            vec![Value::Integer(1)],
            vec![Value::Integer(1), Value::Text("1".into())],
            vec![Value::Integer(0), Value::Integer(1)],
            vec![Value::Integer(1), Value::Integer(-1)],
        ] {
            refuses(content_identity(&[row]), "recording content identity");
        }
    }

    #[test]
    /// Checkout and tracked row decoders preserve native shapes and counter signs.
    /// # Arguments
    /// No arguments.
    /// # Returns
    /// Unit after null/text heads, counters and all tracked scalar types are checked.
    /// # Panics
    /// Panics on a coerced fact or invalid accepted counter.
    fn checkout_and_tracked_facts_are_exact() {
        let valid = vec![
            Value::Text("work".into()),
            Value::Null,
            Value::Integer(0),
            Value::Integer(0),
        ];
        let rows = vec![valid.clone()];
        let facts = checkout_facts(&rows).unwrap();
        assert_eq!(facts.checkout_id, "work");
        assert_eq!(facts.cursor, None);
        assert_eq!((*facts.generation, *facts.pending), (0, 0));
        let mut head = valid.clone();
        head[1] = Value::Text("selected".into());
        assert_eq!(
            checkout_facts(&[head]).unwrap().cursor.as_deref(),
            Some("selected")
        );
        for rows in [vec![], vec![valid.clone(), valid.clone()]] {
            refuses(checkout_facts(&rows), "recording sole checkout required");
        }
        refuses(checkout_facts(&[vec![]]), "recording checkout shape");
        for index in [0, 2, 3] {
            let mut row = valid.clone();
            row[index] = Value::Null;
            refuses(checkout_facts(&[row]), "recording checkout shape");
        }
        for index in [2, 3] {
            let mut row = valid.clone();
            row[index] = Value::Integer(-1);
            refuses(checkout_facts(&[row]), "recording counters");
        }
        let mut row = valid;
        row[1] = Value::Integer(1);
        refuses(checkout_facts(&[row]), "recording head type");
        let tracked = vec![
            Value::Integer(1),
            Value::Text("a".into()),
            Value::Integer(2),
            Value::Integer(1),
            Value::Integer(1),
        ];
        let facts = tracked_facts(&tracked).unwrap();
        assert_eq!(
            (
                *facts.id,
                facts.path.as_str(),
                *facts.rid,
                *facts.mode,
                *facts.removed
            ),
            (1, "a", 2, 1, 1)
        );
        for index in 0..5 {
            let mut row = tracked.clone();
            row[index] = Value::Null;
            refuses(tracked_facts(&row), "recording tracked row type");
        }
        refuses(tracked_facts(&[]), "recording tracked row type");
    }

    #[test]
    /// Fingerprint conversions retain native NUL behavior and debit the borrowed ledger.
    /// # Arguments
    /// No arguments.
    /// # Returns
    /// Unit after exact checksum, conversion-shape and remaining-capacity controls.
    /// # Panics
    /// Panics on witness replacement, accepted NULL conversions or a reset budget.
    fn fingerprint_conversion_is_exact_and_cumulative() {
        let content = bounds().content;
        let row = vec![
            Value::Blob(b"0".to_vec()),
            Value::Blob(b"date\0ignored".to_vec()),
            Value::Blob(b"NULL".to_vec()),
            Value::Blob(b"NULL".to_vec()),
        ];
        let mut work = Budget::new(content).unwrap();
        assert_eq!(
            fingerprint_from_conversion(std::slice::from_ref(&row), 7, &mut work).unwrap(),
            format!(
                "7/{}",
                crate::content_hash::hex(&crate::artifact_checksum::md5(b"0dateNULLNULL"))
            )
        );
        for rows in [vec![], vec![row.clone(), row.clone()]] {
            refuses(
                fingerprint_from_conversion(&rows, 7, &mut work),
                "recording fingerprint receipt missing",
            );
        }
        refuses(
            fingerprint_from_conversion(&[vec![]], 7, &mut work),
            "recording fingerprint receipt shape",
        );
        for index in 0..4 {
            let mut bad = row.clone();
            bad[index] = Value::Null;
            refuses(
                fingerprint_from_conversion(&[bad], 7, &mut work),
                "recording fingerprint conversion unavailable",
            );
        }
        let debit = 2 * (1 + 12 + 4 + 4) + 64;
        let limits = Limits {
            max_total_decoded_bytes: debit,
            ..content
        };
        let mut exact = Budget::new(limits).unwrap();
        fingerprint_from_conversion(std::slice::from_ref(&row), 7, &mut exact).unwrap();
        refuses(exact.charge_decoded(1), "total decoded content limit");
        let mut short = Budget::new(limits).unwrap();
        short.charge_decoded((debit - 1) as usize).unwrap();
        refuses(
            fingerprint_from_conversion(&[row], 7, &mut short),
            "total decoded content limit",
        );
    }

    #[tokio::test]
    /// Real bounded SQL, hash and preflight helpers honor finite and predebited limits.
    /// # Arguments
    /// No arguments.
    /// # Returns
    /// Unit after exact boundaries and unchanged persistent blob inventory are checked.
    /// # Panics
    /// Panics on an accepted invalid bound, reset allowance or fixture mutation.
    async fn real_helper_bounds_preserve_inventory() {
        let temp = tempfile::tempdir().unwrap();
        let mut owner = initialized(&temp.path().join("repo")).await;
        let b = bounds();
        let mut tx = owner.store.begin_write().await.unwrap();
        let before = tx.query("SELECT * FROM blob ORDER BY rid").await.unwrap();
        let mut work = Budget::new(b.content).unwrap();
        for (count, width) in [(0, 8), (1, 0)] {
            refuses(
                bounded_rows(&mut tx, "SELECT 1", vec![], count, width, &mut work).await,
                "recording SQL limits",
            );
        }
        assert_eq!(
            bounded_rows(&mut tx, "SELECT 1", vec![], 1, 8, &mut work)
                .await
                .unwrap(),
            vec![vec![Value::Integer(1)]]
        );
        refuses(
            bounded_rows(&mut tx, "SELECT 1", vec![], 1, 7, &mut work).await,
            "recording SQL width limit",
        );
        let tiny = Limits {
            max_total_decoded_bytes: 1,
            ..b.content
        };
        refuses(
            bounded_rows(
                &mut tx,
                "SELECT 1",
                vec![],
                1,
                8,
                &mut Budget::new(tiny).unwrap(),
            )
            .await,
            "total decoded content limit",
        );
        let exact = Limits {
            max_total_decoded_bytes: 67,
            ..b.content
        };
        let mut hash_work = Budget::new(exact).unwrap();
        assert_eq!(
            native_name(b"abc", &mut hash_work).unwrap(),
            "3a985da74fe225b2045c172d6bd390bd855f086e3e9d525b46bfe24511431532"
        );
        refuses(hash_work.charge_decoded(1), "total decoded content limit");
        let mut short = Budget::new(exact).unwrap();
        short.charge_decoded(1).unwrap();
        refuses(
            native_name(b"abc", &mut short),
            "total decoded content limit",
        );
        tx.recording_preflight(b, &mut work).await.unwrap();
        for (input_bytes, entries) in [(0, b.parser.entries), (b.parser.input_bytes, 0)] {
            let limits = AdmissionLimits {
                parser: crate::artifact::ParseLimits {
                    input_bytes,
                    entries,
                    ..b.parser
                },
                ..b
            };
            refuses(
                tx.recording_preflight(limits, &mut work).await,
                "recording admission limits",
            );
        }
        let low = AdmissionLimits {
            parser: crate::artifact::ParseLimits {
                input_bytes: 1,
                ..b.parser
            },
            ..b
        };
        refuses(
            tx.recording_preflight(low, &mut work).await,
            "recording text preflight limit",
        );
        // This exact first-table SQL debit leaves no room for its nonempty UUID sum.
        let sql = "SELECT count(*),coalesce(max(coalesce(length(CAST(uuid AS BLOB)),0)),0),coalesce(sum(coalesce(length(CAST(uuid AS BLOB)),0)),0) FROM blob";
        let first = Limits {
            max_total_decoded_bytes: (sql.len() + 96) as u64,
            ..b.content
        };
        refuses(
            tx.recording_preflight(b, &mut Budget::new(first).unwrap())
                .await,
            "total decoded content limit",
        );
        assert_eq!(
            tx.query("SELECT * FROM blob ORDER BY rid").await.unwrap(),
            before
        );
        tx.rollback().await.unwrap();
    }

    #[tokio::test]
    /// The proof refuses a check-in that it reads as part of a private branch when
    /// Fossil's `private` table does not list it, so the check-in is public. The test
    /// reads a public check-in on `trunk` as a check-in of a private branch, and the
    /// read writes no row.
    /// # Arguments
    /// No arguments.
    /// # Returns
    /// Unit after the refusal.
    /// # Panics
    /// Panics if the commit fails, the read admits the check-in, or the read writes a row.
    async fn a_check_in_of_a_private_branch_must_be_private() {
        use crate::storage::{PrivateRecordingOutcome, PrivateRecordingRequest, TrackingLimits};
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let root = std::fs::canonicalize(root).unwrap();
        let mut owner = initialized(&temp.path().join("repo")).await;
        let b = bounds();
        let tracking = TrackingLimits {
            paths: 8,
            path_bytes: 4096,
            components: 32,
            retained_bytes: 1 << 20,
            io_buffer_bytes: 1024,
        };
        std::fs::write(root.join("a"), b"a").unwrap();
        let view = owner.register_checkout("work", &root, b).await.unwrap();
        let view = owner
            .add_files("work", &["a"], &view, b, tracking)
            .await
            .unwrap();
        let request = PrivateRecordingRequest {
            clock: None,
            hash_every_file: false,
            expected: &view,
            paths: &["a"],
            actor: b"Owner",
            comment: b"c",
            date: b"2026-11-20T00:00:01",
        };
        let outcome = owner
            .commit_private_tracked_files("work", request, b, tracking)
            .await
            .unwrap();
        assert!(matches!(
            outcome,
            PrivateRecordingOutcome::Recorded { private: false, .. }
        ));
        // The head of the working copy is the new public check-in.
        let native_name = owner.checkout_view("work", b).await.unwrap().head;
        let mut tx = owner.store.begin_write().await.unwrap();
        let before = tx.query("SELECT * FROM blob ORDER BY rid").await.unwrap();
        let mut work = Budget::new(b.content).unwrap();
        let mut parse = ParseWork::new(b.parser).unwrap();
        refuses(
            tx.read_walked(
                &owner.principal,
                native_name,
                LineKind::Branch,
                true,
                false,
                b,
                &mut work,
                &mut parse,
            )
            .await
            .map(|_| ()),
            EXACT_PARENTS,
        );
        assert_eq!(
            tx.query("SELECT * FROM blob ORDER BY rid").await.unwrap(),
            before
        );
    }

    #[tokio::test]
    /// Identity lookup refuses unavailable identities, and a read refuses a delta loop.
    ///
    /// No control rewrites a row.
    /// # Arguments
    /// No arguments.
    /// # Returns
    /// Unit after canonical, malformed, missing and delta-backed identity controls.
    /// # Panics
    /// Panics on admitted unavailable content, the wrong cause or a persistent repair.
    async fn full_content_lookup_preserves_native_identity() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        let mut owner = initialized(&repo).await;
        let mut tx = owner.store.begin_write().await.unwrap();
        let before = tx.query("SELECT * FROM blob ORDER BY rid").await.unwrap();
        let mut work = Budget::new(bounds().content).unwrap();
        let mut names = tx
            .connection()
            .query("SELECT uuid FROM blob WHERE rid=1", ())
            .await
            .unwrap();
        let name = names
            .next()
            .await
            .unwrap()
            .unwrap()
            .get::<String>(0)
            .unwrap();
        assert!(names.next().await.unwrap().is_none());
        drop(names);
        let (rid, receipt, bytes) = tx
            .recorded_content(&owner.principal, &name, &mut work)
            .await
            .unwrap();
        assert_eq!((rid, receipt), (1, 1));
        assert!(!bytes.is_empty());
        for invalid in ["".into(), "A".repeat(64), "g".repeat(40), "a".repeat(63)] {
            refuses(
                tx.recorded_content(&owner.principal, &invalid, &mut work)
                    .await,
                "recording native name grammar",
            );
        }
        refuses(
            tx.recorded_content(&owner.principal, &"0".repeat(64), &mut work)
                .await,
            "recording full content unavailable",
        );
        assert_eq!(
            tx.query("SELECT * FROM blob ORDER BY rid").await.unwrap(),
            before
        );
        // A row stored as a delta has an identity. Its read walks the chain, and a
        // loop fails it. A fresh ledger has no cached copy of the root.
        tx.execute("INSERT INTO delta(rid,srcid) VALUES(1,1)")
            .await
            .unwrap();
        assert_eq!(
            tx.recorded_identity(&name, &mut work).await.unwrap(),
            (1, 1)
        );
        refuses(
            tx.recorded_content(
                &owner.principal,
                &name,
                &mut Budget::new(bounds().content).unwrap(),
            )
            .await,
            "content delta cycle or invalid RID",
        );
        assert_eq!(
            tx.rollback().await.unwrap_err().operation,
            "content delta cycle or invalid RID"
        );
        drop(owner);
        drop(LocalOwnerRepository::open(&repo, bounds()).await.unwrap());
    }

    #[test]
    /// Scalar decoders preserve exact native type and cardinality requirements.
    /// # Arguments
    /// No arguments.
    /// # Returns
    /// Unit after every malformed provider shape refuses.
    /// # Panics
    /// Panics if a coercion or ambiguous cardinality is accepted.
    fn scalar_is_exact() {
        assert_eq!(scalar_i64(&[vec![Value::Integer(2)]]).unwrap(), 2);
        for rows in [
            vec![],
            vec![vec![]],
            vec![vec![Value::Null]],
            vec![vec![Value::Real(2.0)]],
            vec![vec![Value::Text("2".into())]],
            vec![vec![Value::Integer(1)], vec![Value::Integer(2)]],
        ] {
            assert!(scalar_i64(&rows).is_err());
        }
    }

    #[tokio::test]
    /// Generic fingerprint verification uses its embedded historical witness.
    /// # Arguments
    /// No arguments.
    /// # Returns
    /// Unit when old-witness algorithm compatibility remains independent of policy.
    /// # Panics
    /// Panics on latest-witness substitution, noncanonical spelling or fixture failure.
    /// The extra receipt is explicit unit fixture SQL, never a produced/admitted history.
    async fn generic_fingerprint_verifies_exact_embedded_receipt() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        let content = Limits {
            max_stored_bytes: 1 << 20,
            max_output_bytes: 1 << 20,
            max_total_stored_bytes: 64 << 20,
            max_total_decoded_bytes: 256 << 20,
        };
        let parser = crate::artifact::ParseLimits {
            input_bytes: 4 << 20,
            cards: 65536,
            owned_bytes: 16 << 20,
            entries: 8192,
        };
        let mut owner = LocalOwnerRepository::initialize(
            &repo,
            InitializeOptions {
                repository_id: "0123456789abcdef0123456789abcdef01234567",
                owner_id: "owner",
                date: "2026-11-20T00:00:00",
                user: b"Owner",
                password: "secret",
                sha1: false,
                content_limits: content,
                parse_limits: parser,
            },
        )
        .await
        .unwrap();
        let mut tx = owner.store.begin_write().await.unwrap();
        let mut work = Budget::new(content).unwrap();
        let first = tx.recording_fingerprint(1, 4096, &mut work).await.unwrap();
        for receipt in [0, -1, i64::from(i32::MAX) + 1] {
            refuses(
                tx.recording_fingerprint(receipt, 4096, &mut work).await,
                "recording fingerprint witness",
            );
        }
        refuses(
            tx.recording_fingerprint(1, 1, &mut work).await,
            "recording fingerprint conversion bound",
        );
        let sizes = tx.query("SELECT coalesce(length(CAST(uid AS BLOB)),0)+coalesce(length(CAST(mtime AS BLOB)),0)+coalesce(length(CAST(nonce AS BLOB)),0)+coalesce(length(CAST(ipaddr AS BLOB)),0) FROM rcvfrom WHERE rcvid=1").await.unwrap();
        let bound = (scalar_i64(&sizes).unwrap() as usize) * 2 + 128;
        assert_eq!(
            tx.recording_fingerprint(1, bound, &mut work).await.unwrap(),
            first
        );
        refuses(
            tx.recording_fingerprint(1, bound - 1, &mut work).await,
            "recording fingerprint conversion bound",
        );

        tx.execute(
            "INSERT INTO rcvfrom(uid,mtime,nonce,ipaddr) VALUES(0,julianday('now'),NULL,NULL)",
        )
        .await
        .unwrap();
        assert_eq!(
            tx.verify_recording_fingerprint(&first, 4096, &mut work)
                .await
                .unwrap(),
            1
        );
        assert!(
            tx.verify_recording_fingerprint(
                &format!("01/{}", first.split_once('/').unwrap().1),
                4096,
                &mut work
            )
            .await
            .is_err()
        );
        assert!(
            tx.verify_recording_fingerprint(
                "999/00000000000000000000000000000000",
                4096,
                &mut work
            )
            .await
            .is_err()
        );
        tx.execute("UPDATE rcvfrom SET mtime=1e100 WHERE rcvid=2")
            .await
            .unwrap();
        let before = tx
            .query("SELECT * FROM rcvfrom ORDER BY rcvid")
            .await
            .unwrap();
        refuses(
            tx.recording_fingerprint(2, 4096, &mut work).await,
            "recording fingerprint conversion unavailable",
        );
        assert_eq!(
            tx.query("SELECT * FROM rcvfrom ORDER BY rcvid")
                .await
                .unwrap(),
            before
        );
        tx.rollback().await.unwrap();
    }

    /// Emit the creation artifact of task `n`, with a 21-byte title.
    /// # Arguments
    /// * `n` - The number of the task, which spells its Gest ID and K card.
    /// # Returns
    /// The canonical artifact bytes.
    /// # Panics
    /// Panics if the fixture values are invalid.
    fn small_task(n: u32) -> Vec<u8> {
        let id: String = format!("{n:032x}")
            .bytes()
            .map(|b| {
                char::from(if b.is_ascii_digit() {
                    b'k' + b - b'0'
                } else {
                    b'u' + b - b'a'
                })
            })
            .collect();
        let task =
            crate::gest_task_values::task_from_values(crate::gest_task_values::TaskValueInputs {
                gest_id: serde_json::json!(id),
                project_id: serde_json::json!("klmnopqrstuvwxyzklmnopqrstuvwxyz"),
                title: serde_json::json!(format!("Small task {n:>10}")),
                priority: serde_json::Value::Null,
                status: serde_json::json!("open"),
                description: serde_json::json!(""),
                assigned_to: serde_json::Value::Null,
                metadata: serde_json::json!({}),
                resolved_at: serde_json::Value::Null,
                created_at: serde_json::json!("2026-11-18T12:00:00Z"),
                updated_at: serde_json::json!("2026-11-18T12:00:00Z"),
            })
            .unwrap();
        let date = crate::native_date::NativeDate::parse(b"2026-11-18T12:00:00Z").unwrap();
        crate::task_ticket::task_creation_bytes(
            &task,
            format!("{n:040x}").as_bytes(),
            b"gest agent",
            date,
            65_536,
        )
        .unwrap()
    }

    /// Store the project of [`small_task`] through the writer.
    /// # Arguments
    /// * `owner` - The admitted owner.
    /// * `limits` - The ceilings of the call.
    /// # Panics
    /// Panics if the write fails.
    async fn small_project(owner: &mut LocalOwnerRepository, limits: crate::storage::IssueLimits) {
        let project = crate::gest_project_values::project_from_values(
            crate::gest_project_values::ProjectValueInputs {
                gest_id: serde_json::json!("klmnopqrstuvwxyzklmnopqrstuvwxyz"),
                archived_at: serde_json::Value::Null,
                created_at: serde_json::json!("2026-11-18T12:00:00Z"),
                updated_at: serde_json::json!("2026-11-18T12:00:00Z"),
            },
        )
        .unwrap();
        let date = crate::native_date::NativeDate::parse(b"2026-11-18T12:00:00Z").unwrap();
        let artifact = crate::gest_ticket::project_creation_bytes(
            &project,
            b"ffffffffffffffffffffffffffffffffffffffff",
            b"gest agent",
            date,
            65_536,
        )
        .unwrap();
        owner
            .create_private_issue(
                crate::storage::PrivateIssueRequest {
                    artifact: &artifact,
                },
                limits,
            )
            .await
            .unwrap();
    }

    #[tokio::test]
    /// The checks that every command runs charge the same at 3, 6 and 12 issues.
    ///
    /// The checks read no row whose count grows with the history, so the charge of a
    /// command depends only on what the command itself reads.
    /// # Panics
    /// Panics if a write or a check fails, or if the charge changes with the count.
    async fn the_checks_of_each_command_do_not_grow_with_issues() {
        let temp = tempfile::tempdir().unwrap();
        let mut owner = initialized(&temp.path().join("repo")).await;
        let limits = crate::storage::IssueLimits {
            admission: bounds(),
            sql_rows: 100_000,
            sql_bytes: 64 << 20,
        };
        small_project(&mut owner, limits).await;
        let mut used = Vec::new();
        for n in 0..12 {
            let artifact = small_task(n);
            owner
                .create_private_issue(
                    crate::storage::PrivateIssueRequest {
                        artifact: &artifact,
                    },
                    limits,
                )
                .await
                .unwrap();
            if [3, 6, 12].contains(&(n + 1)) {
                let mut work = Budget::new(bounds().content).unwrap();
                let mut tx = owner.store.begin_write().await.unwrap();
                tx.check_admission_budgeted(&owner.principal, &mut work)
                    .await
                    .unwrap();
                tx.check_recording_state(&owner.principal, bounds(), &mut work)
                    .await
                    .unwrap();
                tx.rollback().await.unwrap();
                used.push(work.decoded());
            }
        }
        assert!(used[0] > 0);
        assert_eq!(used, vec![used[0]; 3]);
    }

    #[tokio::test]
    /// Each content read checks the owner again, but charges the schema surfaces once per admission.
    /// # Panics
    /// Panics if a repeated check charges the schema again before a new admission.
    async fn repeated_owner_checks_reserve_the_schema_once_per_admission() {
        let temp = tempfile::tempdir().unwrap();
        let mut owner = initialized(&temp.path().join("repo")).await;
        let mut work = Budget::new(bounds().content).unwrap();
        let mut tx = owner.store.begin_write().await.unwrap();
        tx.validate_recording_principal_budgeted(&owner.principal, &mut work)
            .await
            .unwrap();
        let once = work.decoded();
        assert!(once > 0);
        for _ in 0..3 {
            tx.validate_recording_principal_budgeted(&owner.principal, &mut work)
                .await
                .unwrap();
        }
        assert_eq!(work.decoded(), once);
        work.begin_admission();
        tx.validate_recording_principal_budgeted(&owner.principal, &mut work)
            .await
            .unwrap();
        assert_eq!(work.decoded(), 2 * once);
        tx.rollback().await.unwrap();
    }

    #[test]
    /// The retained charge counts TEXT and BLOB bytes exactly, and nothing for other values.
    /// # Panics
    /// Panics if the charge differs from the exact variable-width bytes.
    fn retained_text_charges_exact_variable_width_bytes() {
        let rows = vec![
            vec![
                Value::Text("abc".into()),
                Value::Blob(vec![0, 1]),
                Value::Integer(7),
            ],
            vec![Value::Null, Value::Real(1.5), Value::Text(String::new())],
        ];
        let mut work = Budget::new(bounds().content).unwrap();
        charge_retained_text(&rows, &mut work).unwrap();
        assert_eq!(work.decoded(), 5);
        let exact = Limits {
            max_total_decoded_bytes: 4,
            ..bounds().content
        };
        refuses(
            charge_retained_text(&rows, &mut Budget::new(exact).unwrap()),
            "total decoded content limit",
        );
    }
}
