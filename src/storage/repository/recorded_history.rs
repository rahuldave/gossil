//! Validate exact private history and native projections after admission of the immutable root.
//!
//! This validator grants no schema, owner, checkout-root or provider authority.
//! Its caller must authenticate those sealed facts and the unchanged public S.
//!
//! ## Recommendations
//! Admit this family only together with the immutable catalog6 boundary.
use super::history_proof::{Replay, SharedTables};
use super::issue_ticket::assign_tags;
use super::recording_manifest::{
    ManifestFile, ManifestParent, PrivateManifestSpec, PrivateParents, build_private_manifest,
};
use super::update::{at_most_one, because, columns, ensure, text_value};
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
}
/// Name the line of check-ins that a repository holds beside its root.
///
/// The check-ins form one line from the empty root. It is either the private line,
/// whose check-ins name the root as their last parent, or the shared line on `trunk`,
/// whose check-ins each name one parent. A repository holds at most one of the two lines
/// until shared commits beside private files exist.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LineKind {
    /// The check-ins of the private line, on the branch `gossil-private/<server-code>`.
    Private,
    /// The check-ins of the shared line, on `trunk`.
    Shared,
}

/// Retain the authenticated history used by the private recorder.
pub(super) struct RecordedHistory {
    /// Authenticated empty public root, independently admitted by the caller.
    pub(super) shared: RecordedCommit,
    /// The line of the check-ins.
    pub(super) kind: LineKind,
    /// The newest check-ins that the reader kept, oldest first. The full proof keeps
    /// only the newest check-in.
    pub(super) commits: Vec<RecordedCommit>,
    /// The count of check-ins of the private chain that the reader read.
    pub(super) checkins: usize,
    /// Exact branch derived from the authenticated replica server-code.
    pub(super) branch: String,
}

/// Name how much of the private chain [`WriteTransaction::walk_recorded_history`] reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reach {
    /// Every check-in and the row of each of its files, for the full proof. The walk
    /// reads no file content, because the proof reads every stored artifact once before it.
    Proof,
    /// At most the second number of check-in manifests, newest first, for a page of
    /// the timeline. For the first number of them, which the page skips, the walk
    /// keeps only the hash, which it uses to find a loop. It reads no file content,
    /// and each check-in has an empty file list.
    Manifests(usize, usize),
    /// The selected check-in and its parent, for a commit. The walk reads the row of
    /// each of their files, and not its content.
    Parent,
}

/// Hold the facts of one check-in that a walk kept, after it dropped the manifest.
pub(super) struct WalkedCommit {
    /// The identity, date, receipt and files of the check-in.
    pub(super) commit: RecordedCommit,
    /// The U card of the manifest, when it has one.
    pub(super) user: Option<Vec<u8>>,
    /// The C card of the manifest, when it has one.
    pub(super) comment: Option<Vec<u8>>,
    /// The receipt of each file, in the order of the files, when the walk checked them.
    pub(super) receipts: Vec<i64>,
}

/// Hold what one walk of the private chain read.
///
/// The walk keeps the facts of each check-in, and not its manifest or the parse of
/// the manifest. So its memory follows the facts that it keeps and the largest
/// manifest, and not the size of every manifest of the history.
pub(super) struct Walk {
    /// The shared root.
    pub(super) shared: RecordedCommit,
    /// The U and C cards of the shared root, when it has them.
    pub(super) shared_cards: (Option<Vec<u8>>, Option<Vec<u8>>),
    /// The private branch derived from the server code.
    pub(super) branch: String,
    /// The line of the check-ins, from the tip. A repository with no check-in has the
    /// private line.
    pub(super) kind: LineKind,
    /// The ID of the sole checkout.
    pub(super) checkout_id: String,
    /// The hash of the version that the checkout is at, or `None` when it is at the
    /// shared root. It is the combined head, or the shared head when the checkout is at
    /// a check-in of the shared line. The walk starts at the tip of the line, which can
    /// be a later version.
    pub(super) current: Option<String>,
    /// The generation of the checkout. Each commit and each update adds 1, so it is at
    /// least the count of check-ins of the private line.
    pub(super) generation: i64,
    /// The pending version of the checkout.
    pub(super) pending: i64,
    /// The facts of each check-in kept, oldest first. The full proof keeps only the
    /// newest check-in, without its cards.
    pub(super) commits: Vec<WalkedCommit>,
    /// The count of check-ins that the walk read.
    pub(super) read: usize,
    /// The replay of each check-in, which only the full proof makes.
    pub(super) replay: Option<Replay>,
    /// The count of newest check-ins that the walk read and did not keep.
    pub(super) skipped: usize,
    /// True when the walk reached the shared root, so it read the whole chain.
    pub(super) complete: bool,
}

impl Walk {
    /// Keep the check-ins of the walk as a history.
    /// # Returns
    /// The shared root, the check-ins read, oldest first, and the branch.
    pub(super) fn history(self) -> RecordedHistory {
        RecordedHistory {
            shared: self.shared,
            kind: self.kind,
            commits: self
                .commits
                .into_iter()
                .map(|walked| walked.commit)
                .collect(),
            checkins: self.read,
            branch: self.branch,
        }
    }
}

/// The refusal of a chain whose length is not the generation of the checkout.
const MISMATCH: &str = "recording generation/history mismatch";

/// Describe a newly inserted private manifest and its complete captured file tree.
pub(super) struct ProjectionInput<'a> {
    /// Native identity of the newly inserted manifest.
    pub(super) rid: i64,
    /// The parse of the canonical full manifest, which the projection takes.
    pub(super) artifact: crate::artifact::ParsedArtifact,
    /// Complete captured tree with actual native content identities.
    pub(super) files: &'a [RecordedFile],
}

impl RecordedHistory {
    /// Borrow the effective recorded complete tree.
    /// # Arguments
    /// No arguments; reads this privately authenticated history only.
    /// # Returns
    /// The selected L tree, or empty S tree before first recording.
    /// # Errors
    /// This immutable accessor cannot fail.
    pub(super) fn current_files(&self) -> &[RecordedFile] {
        self.commits.last().unwrap_or(&self.shared).files.as_slice()
    }
}

/// Check one recorded check-in against its parent, as replay writes it.
///
/// The check-in must take a later receipt and a later date than its parent, must
/// change a file, and must be the canonical manifest of its own parents, files,
/// user, comment, date and branch. A file of the parent that the check-in leaves out
/// is a removal, as after `fossil rm`. The full
/// proof checks each check-in this way, and a commit checks its parent.
///
/// The manifest is canonical when the SHA3-256 of the manifest that replay builds is
/// its name. Its bytes were checked against that name when they were read, so the
/// check needs no copy of them. Gossil names each manifest with SHA3-256, also in a
/// repository whose hash policy is SHA1, and the walk refuses a manifest with another
/// name with `recording manifest hash policy` before this check.
/// # Arguments
/// * `place` - The line of the check-in, and true when its parent is the shared
///   root. A check-in of the shared line names only its parent, and has no T card.
/// * `read` - The facts of the check-in, and the length of its manifest.
/// * `previous` - The parent, or the shared root.
/// * `shared` - The shared root.
/// * `branch` - The private branch.
/// * `work` - The ledger of the operation.
/// * `width` - The largest manifest that the build may make.
/// # Returns
/// Success when the check-in is the one that replay would write.
/// # Errors
/// Refuses each difference, exhausted work and a manifest that cannot be built.
fn check_recorded_commit(
    place: (LineKind, bool),
    read: (&WalkedCommit, usize),
    previous: &RecordedCommit,
    shared: &RecordedCommit,
    branch: &str,
    work: &mut Budget,
    width: usize,
) -> Result<(), StorageError> {
    let (kind, first) = place;
    let (walked, length) = read;
    let commit = &walked.commit;
    // Issue receipts may fall between check-ins, so the chain only increases.
    let previous_receipt = previous.receipt;
    if commit.receipt <= previous_receipt {
        return Err(StorageError::state("recording exact receipt sequence"));
    }
    work.charge_decoded(
        length
            .checked_mul(4)
            .and_then(|n| n.checked_add(commit.files.len().checked_mul(512)?))
            .ok_or_else(|| StorageError::state("recording projection capacity overflow"))?,
    )?;
    if !commit.julian.is_finite()
        || commit.julian <= previous.julian
        || commit.julian <= shared.julian
    {
        return Err(StorageError::state("recording SQL parent date ordering"));
    }
    if commit.files.len() == previous.files.len()
        && commit
            .files
            .iter()
            .zip(&previous.files)
            .all(|(a, b)| a.path == b.path && a.hash == b.hash && a.mode == b.mode)
    {
        return Err(StorageError::state(
            "recording unchanged historical commit unsupported",
        ));
    }
    // A path of the parent that the check-in leaves out is a removal, as after
    // `fossil rm`. Each manifest is a full baseline, so a removal needs no card.
    let shared = ManifestParent {
        hash: &shared.hash,
        date: &shared.date,
    };
    let parents = if kind == LineKind::Shared {
        PrivateParents::Trunk {
            parent: ManifestParent {
                hash: &previous.hash,
                date: &previous.date,
            },
        }
    } else if first {
        PrivateParents::First { shared }
    } else {
        PrivateParents::Later {
            previous: ManifestParent {
                hash: &previous.hash,
                date: &previous.date,
            },
            shared,
        }
    };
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
            parents,
            files: &files,
            actor,
            comment,
            date: &commit.date,
            branch,
        },
        work,
        width,
    )?;
    if canonical.len() != length || native_name(&canonical, work)? != commit.hash {
        return Err(StorageError::state("recording noncanonical full manifest"));
    }
    Ok(())
}

/// Drop what the full proof no longer needs of the check-in that it just replayed.
///
/// The proof keeps the newest check-in, whose files the checks of the checkout need,
/// and drops its cards. It drops each older check-in once its parent has been read,
/// so the walk holds at most the newest check-in and one check-in that waits.
/// # Arguments
/// * `kept` - The check-ins kept, newest first, whose last one was just replayed.
fn forget_checked(kept: &mut Vec<WalkedCommit>) {
    if kept.len() > 1 {
        kept.pop();
        return;
    }
    for head in kept.iter_mut() {
        head.user = None;
        head.comment = None;
    }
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

/// Retain ordered borrowed names of newly added files after complete row validation.
/// # Arguments
/// * `rows` - Exact five-column tracked facts already checked by `tracked_facts`.
/// * `work` - Borrowed ledger charged for every row before retaining references.
/// # Returns
/// Names whose native content identity is zero, in the original row order.
/// # Errors
/// Refuses capacity overflow or exhausted work before building the collection.
fn collect_pending_references<'a>(
    rows: &'a [Vec<Value>],
    work: &mut Budget,
) -> Result<Vec<&'a String>, StorageError> {
    work.charge_decoded(
        rows.len()
            .checked_mul(16)
            .ok_or_else(|| StorageError::state("recording pending reference allocation"))?,
    )?;
    Ok(rows
        .iter()
        .filter_map(|row| match row.as_slice() {
            [_, Value::Text(path), Value::Integer(0), _, _] => Some(path),
            _ => None,
        })
        .collect())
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

/// Borrow the exact canonical replica identity from one config result.
/// # Arguments
/// * `rows` - Complete server-code query result.
/// # Returns
/// Borrowed forty-byte lowercase hexadecimal identity without allocation.
/// # Errors
/// Rejects missing/ambiguous rows, nontext values and noncanonical grammar.
fn replica_identity(rows: &[Vec<Value>]) -> Result<&str, StorageError> {
    let [identity] = rows else {
        return Err(StorageError::state("recording replica missing"));
    };
    let [Value::Text(server)] = identity.as_slice() else {
        return Err(StorageError::state("recording replica type"));
    };
    if server.len() != 40
        || !server
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(StorageError::state("recording replica grammar"));
    }
    Ok(server)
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
                "g_path_scope",
                "coalesce(length(CAST(path AS BLOB)),0)+coalesce(length(CAST(scope AS BLOB)),0)+coalesce(length(CAST(checkout_id AS BLOB)),0)",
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
        if !matches!(name.len(), 40 | 64)
            || !name
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(StorageError::state("recording native name grammar"));
        }
        // blob.uuid is unique, so the lookup reads one row in one statement.
        let rows=unique_row(self,"SELECT rid,rcvid FROM blob WHERE uuid=?1 AND typeof(rid)='integer' AND typeof(rcvid)='integer' AND size>=0",vec![Value::Text(name.into())],64,work).await?;
        content_identity(&rows)
    }

    /// Read the F cards of a parsed manifest, with the row of each file.
    ///
    /// The method reads the identity of each file and no file content.
    /// # Arguments
    /// * `artifact` - The parsed manifest.
    /// * `limits` - The path ceilings.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The files in the order of the manifest, and the receipt of each file.
    /// # Errors
    /// Refuses a path that is not a tracking path, a mode other than plain or
    /// executable, a renamed or deleted file, a missing file row and exhausted work. It
    /// refuses a symlink, mode `l`, as unsupported, because no command of Gossil
    /// writes or records one.
    pub(super) async fn manifest_files(
        &mut self,
        artifact: &crate::artifact::ParsedArtifact,
        limits: AdmissionLimits,
        work: &mut Budget,
    ) -> Result<(Vec<RecordedFile>, Vec<i64>), StorageError> {
        let n = limits.parser.entries;
        let width = limits.parser.input_bytes;
        let mut files = Vec::new();
        let mut receipts = Vec::new();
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
            super::tracking::capture::checked_path(&path, bounds)?;
            let mode = file_mode(file.permissions(), &path)?;
            ensure(file.prior_name().is_none(), "recording rename unsupported")?;
            let name = std::str::from_utf8(
                file.hash()
                    .ok_or(StorageError::state("recording deleted file"))?,
            )
            .map_err(because("recording file hash UTF-8"))?
            .to_owned();
            // Only the identity of each file is read. Its bytes are checked when
            // stored, and by the proof of every stored artifact.
            let (fid, file_receipt) = self.recorded_identity(&name, work).await?;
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

    /// Read one version of the private line, or the shared root, with its files.
    ///
    /// It reads and parses the manifest, and the row of each file, and no file
    /// content. It checks the parents of the manifest as the walk does, and nothing
    /// else, because the caller found the version on the private line.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `hash` - The full hash of the version.
    /// * `limits` - The content and parser ceilings.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// The identity, date, receipt and files of the version.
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
        let (files, _) = self.manifest_files(&artifact, limits, work).await?;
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
        })
    }

    /// Find the tip of the line of check-ins, which is the one leaf other than the shared
    /// root. The root is a leaf beside the private line, as in Fossil, since no check-in
    /// of its branch follows it.
    ///
    /// Each commit keeps the `leaf` table, as Fossil does, and the full proof checks it
    /// against the replay of the history.
    /// # Arguments
    /// * `shared_rid` - The RID of the shared root.
    /// * `width` - The ceiling of one value.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The hash of the tip, or `None` before the first check-in.
    /// # Errors
    /// Refuses two or more such leaves, a malformed hash and SQL failures.
    pub(super) async fn private_tip(
        &mut self,
        shared_rid: i64,
        width: usize,
        work: &mut Budget,
    ) -> Result<Option<String>, StorageError> {
        let rows = bounded_rows(
            self,
            "SELECT CAST(b.uuid AS BLOB) FROM leaf l JOIN blob b ON b.rid=l.rid WHERE l.rid<>?1 ORDER BY l.rid LIMIT 2",
            vec![Value::Integer(shared_rid)],
            2,
            width,
            work,
        )
        .await?;
        let Some(row) = at_most_one(&rows, "recording private line has two tips")? else {
            return Ok(None);
        };
        let [hash] = columns(row, "recording tip shape")?;
        text_value(hash, "recording tip shape").map(Some)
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

    /// Walk the private chain from the selected check-in back to the shared root.
    ///
    /// The walk reads and parses the shared root and each manifest that `reach` names,
    /// and checks that each manifest pairs its parent with the shared root. It refuses
    /// a chain longer than the generation of the checkout as soon as it passes the
    /// generation. With [`Reach::Proof`] it reads the whole chain. With
    /// [`Reach::Manifests`] it stops after its count of manifests. With
    /// [`Reach::Parent`] it reads only the selected check-in and its parent. When any
    /// walk reaches the shared root, it checks that the length of the chain is the
    /// generation.
    ///
    /// When each manifest is full or a delta of the next newer one, a page and a
    /// commit each cost what they read, and not the length of the history. A manifest
    /// that is a delta at the end of a long chain costs one step for each link, as in
    /// Fossil.
    ///
    /// For each check-in, the walk keeps its identity, date, receipt, files, user and
    /// comment. It drops each manifest and its parse once it has them, and keeps only
    /// the length of the manifest. With [`Reach::Proof`] it checks each check-in
    /// against its parent through [`check_recorded_commit`] as soon as it has read the
    /// parent, then replays it through [`WriteTransaction::replay_checkin`], and drops
    /// it unless it is the newest check-in. The parse keeps the bytes of the manifest
    /// that it reads, with no copy, and the check builds the manifest of a check-in
    /// after the parse is dropped. So the proof holds one manifest at a time, in its
    /// parse or in the check, the files of at most three check-ins, and a few facts of
    /// each other check-in. With [`Reach::Parent`] the walk checks only the selected
    /// check-in against its parent. With [`Reach::Manifests`] it keeps only the hash of
    /// each check-in that the page skips, and checks no check-in against its parent.
    ///
    /// The walk reads the identity of each file of a check-in that it checks, and no
    /// file content. The proof reads every stored artifact once, before the walk,
    /// through [`WriteTransaction::prove_content_storage`]. The walk reads a manifest
    /// stored as a delta through its chain, and the cache of `work` keeps each
    /// manifest that the walk read, so the next older one applies one delta.
    /// # Arguments
    /// * `principal` - Owner authenticated by the enclosing catalog6 admission.
    /// * `shared_hash` - Immutable empty public S authenticated by that admission.
    /// * `limits` - Content/parser ceilings.
    /// * `work` - Caller-owned content/SQL/hash allowance.
    /// * `parse` - Caller-owned parser compartments.
    /// * `reach` - How much of the chain to read.
    /// # Returns
    /// The shared root, the branch, the checkout facts, the facts of each check-in
    /// kept, oldest first, the count of check-ins read, the replay of the proof, the
    /// count of newest check-ins skipped, and whether the walk reached the shared root.
    /// # Errors
    /// Rejects a malformed manifest or parent, a cycle, a length that differs from the
    /// generation, a check-in that [`check_recorded_commit`] refuses, exhausted bounds
    /// and SQL failures.
    pub(super) async fn walk_recorded_history(
        &mut self,
        principal: &Principal,
        shared_hash: &str,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut ParseWork,
        reach: Reach,
    ) -> Result<Walk, StorageError> {
        let width = limits.parser.input_bytes;
        let identity = bounded_rows(
            self,
            "SELECT value FROM config WHERE name='server-code'",
            vec![],
            1,
            width,
            work,
        )
        .await?;
        let server = replica_identity(&identity)?;
        work.charge_decoded(server.len() + 15)?;
        let branch = format!("gossil-private/{server}");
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
                .ok_or_else(|| StorageError::state("recording root date"))?
                .to_vec(),
            julian: root
                .date()
                .ok_or_else(|| StorageError::state("recording root Julian date"))?,
            receipt: sreceipt,
            files: vec![],
        };
        // The checkout is at its combined head, or at its shared head when it has no
        // combined head. `None` names the root.
        let checkout = bounded_rows(
            self,
            "SELECT checkout_id,CASE WHEN combined_head IS NULL AND shared_head IS NOT ?1 THEN shared_head ELSE combined_head END,generation,pending_version FROM g_checkout",
            vec![Value::Text(shared_hash.into())],
            1,
            width,
            work,
        )
        .await?;
        let CheckoutFacts {
            checkout_id,
            cursor: current,
            generation,
            pending,
        } = checkout_facts(&checkout)?;
        let (checkout_id, generation, pending) = (checkout_id.clone(), *generation, *pending);
        // The walk starts at the tip of the line, and not at the version that the
        // checkout is at, which an update can move to an older version. A public tip
        // is the tip of the shared line.
        let mut cursor = self.private_tip(srid, width, work).await?;
        let kind = match &cursor {
            Some(tip) if !self.artifact_is_private(tip, work).await? => LineKind::Shared,
            _ => LineKind::Private,
        };
        // A proof and a commit check each check-in against its parent; a page does not.
        let (skip, stop, check) = match reach {
            Reach::Parent => (0, 2, true),
            Reach::Manifests(skip, count) => (skip, count, false),
            Reach::Proof => (0, usize::MAX, true),
        };
        // The facts of each check-in kept, newest first.
        let mut kept: Vec<WalkedCommit> = Vec::new();
        let mut seen = BTreeSet::new();
        let mut read = 0usize;
        // The length of the newest kept manifest, while its check waits for its parent.
        let mut waiting: Option<usize> = None;
        let mut replay =
            (reach == Reach::Proof).then(|| Replay::new(&shared, kind, &branch, width));
        while let Some(hash) = cursor {
            if !seen.insert(hash.clone()) || hash == shared_hash {
                return Err(StorageError::state("recording history cycle"));
            }
            // An honest chain has exactly `generation` check-ins.
            if read as u64 >= generation as u64 {
                return Err(StorageError::state(MISMATCH));
            }
            let (rid, receipt, bytes) = self.recorded_content(principal, &hash, work).await?;
            if hash.len() != 64 {
                return Err(StorageError::state("recording manifest hash policy"));
            }
            charge_manifest_retention(&bytes, work)?;
            // A check needs only the length of the manifest after the parse.
            let length = check.then_some(bytes.len());
            // The parse keeps the bytes, so it holds one copy of a long comment.
            let artifact = parse_owned_recording_budgeted(self, bytes, parse, work).await?;
            let parents = artifact.parents();
            if parents.len() == 1 && parents[0].as_slice() == shared_hash.as_bytes() {
                cursor = None;
            } else if (kind == LineKind::Shared && parents.len() == 1)
                || (kind == LineKind::Private
                    && parents.len() == 2
                    && parents[1].as_slice() == shared_hash.as_bytes())
            {
                // A check-in of the shared line names only the check-in before it, and
                // one of the private line names the one before it and the root.
                cursor = Some(
                    std::str::from_utf8(&parents[0])
                        .map_err(|e| StorageError::caused("recording parent UTF-8", e))?
                        .to_owned(),
                );
            } else {
                return Err(StorageError::state("recording exact paired parents"));
            }
            // A timeline prints no file, so it reads no file content.
            let (files, receipts) = if check {
                self.manifest_files(&artifact, limits, work).await?
            } else {
                (Vec::new(), Vec::new())
            };
            let date = artifact
                .date_token()
                .ok_or_else(|| StorageError::state("recording date missing"))?
                .to_vec();
            let julian = artifact
                .date()
                .ok_or_else(|| StorageError::state("recording Julian date missing"))?;
            // A page keeps no card of a check-in that it skips. The cards leave the
            // artifact with no copy, and the rest of it is freed.
            let (user, comment) = if read >= skip {
                let (user, comment) = artifact.into_user_and_comment();
                (user.map(|card| card.bytes), comment.map(|card| card.bytes))
            } else {
                (None, None)
            };
            let walked = WalkedCommit {
                commit: RecordedCommit {
                    rid,
                    hash,
                    date,
                    julian,
                    receipt,
                    files,
                },
                user,
                comment,
                receipts,
            };
            // This check-in is the parent of the newer one, so the newer one can be
            // checked now.
            if let (Some(newer), Some(child)) = (waiting.take(), kept.last_mut()) {
                check_recorded_commit(
                    (kind, false),
                    (child, newer),
                    &walked.commit,
                    &shared,
                    &branch,
                    work,
                    width,
                )?;
                if let Some(replay) = replay.as_mut() {
                    self.replay_checkin(replay, child, &walked.commit, false, work)
                        .await?;
                    forget_checked(&mut kept);
                }
            }
            read += 1;
            if read > skip {
                kept.push(walked);
                waiting = length;
            }
            // The parent of the oldest check-in is the shared root. A commit checks
            // only the selected check-in, so it checks the root only as its parent.
            if cursor.is_none()
                && (reach == Reach::Proof || read == 1)
                && let (Some(oldest), Some(child)) = (waiting.take(), kept.last_mut())
            {
                check_recorded_commit(
                    (kind, true),
                    (child, oldest),
                    &shared,
                    &shared,
                    &branch,
                    work,
                    width,
                )?;
                if let Some(replay) = replay.as_mut() {
                    self.replay_checkin(replay, child, &shared, true, work)
                        .await?;
                    forget_checked(&mut kept);
                }
            }
            if read >= stop {
                break;
            }
        }
        kept.reverse();
        let complete = cursor.is_none();
        // Each commit and each update adds 1 to the generation, so a chain is never
        // longer than it, and a generation above 0 needs a check-in: an update before
        // the first check-in has nothing to do.
        if (complete && generation > 0 && read == 0)
            || (reach != Reach::Parent && read > 0 && pending < generation)
        {
            return Err(StorageError::state(MISMATCH));
        }
        // The version that the checkout is at must be on the private line.
        if complete
            && let Some(head) = &current
            && !seen.contains(head)
        {
            return Err(StorageError::state(
                "recording checkout version is not on the private line",
            ));
        }
        Ok(Walk {
            shared,
            shared_cards,
            branch,
            kind,
            checkout_id,
            current,
            generation,
            pending,
            commits: kept,
            read,
            replay,
            skipped: read.min(skip),
            complete,
        })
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
    /// * `principal` - Owner authenticated by the enclosing catalog6 admission.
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
        let width = limits.parser.input_bytes;
        // The walk checks each check-in against its parent, and replays it. It keeps
        // the newest check-in only.
        let Walk {
            shared,
            branch,
            kind,
            checkout_id,
            current,
            generation,
            pending,
            commits,
            read,
            replay,
            ..
        } = self
            .walk_recorded_history(principal, shared_hash, limits, work, parse, Reach::Proof)
            .await?;
        let (checkout_id, generation, pending) = (&checkout_id, &generation, &pending);
        let replay = replay.ok_or_else(|| StorageError::state("recording replay missing"))?;
        let issues = self.admit_issues(principal, limits, work, parse).await?;
        self.admit_project_binding(work).await?;
        let clusters = self.admit_clusters(principal, width, work, parse).await?;
        // A failure of the replay, then a difference that the walk found, comes after
        // the checks of the issues, as in the order of the phases of the proof.
        let facts = replay.finish(&clusters.rids)?;
        // The fingerprint names the newest receipt when a commit or an update wrote it.
        let receipts: BTreeSet<i64> = facts
            .checkins
            .iter()
            .map(|(_, receipt)| *receipt)
            .chain(issues.facts.iter().map(|issue| issue.receipt))
            .chain(clusters.receipts.iter().copied())
            .collect();
        // The first private check-in makes the tag of the private branch. A check-in
        // of the shared line makes no tag.
        let (branch_tag, tags) = assign_tags(
            facts
                .checkins
                .last()
                .filter(|_| kind == LineKind::Private)
                .map(|(_, receipt)| *receipt),
            &format!("sym-{branch}"),
            &issues.facts,
        );
        let history = RecordedHistory {
            shared,
            kind,
            commits: commits.into_iter().map(|walked| walked.commit).collect(),
            checkins: read,
            branch,
        };
        // The root stays a leaf beside the private line, since no check-in of its
        // branch follows it. The first check-in of the shared line follows it.
        let mut leaves = Vec::new();
        if kind == LineKind::Private || history.commits.is_empty() {
            leaves.push(vec![Value::Integer(history.shared.rid)]);
        }
        if let Some(last) = history.commits.last() {
            leaves.push(vec![Value::Integer(last.rid)]);
        }
        self.expect_shared_tables(
            SharedTables {
                shared_rid: history.shared.rid,
                kind,
                shared_hash: history.shared.hash.clone(),
                shared_receipt: history.shared.receipt,
                replay: facts,
                branch_tag,
                tags,
                leaves,
                clusters,
            },
            &issues,
            width,
            work,
        )
        .await?;
        // The checkout can be at an older version than the tip, after an update. The
        // walk kept only the tip, so an older version is read again.
        let older;
        let selected = match (&current, history.commits.last()) {
            (None, _) => &history.shared,
            (Some(head), Some(tip)) if *head == tip.hash => tip,
            (Some(head), _) => {
                older = self
                    .recorded_version(principal, head, limits, work, parse)
                    .await?;
                &older
            }
        };
        // The racy stamp of a commit or an update, and the undo keys, may stand beside
        // the three native keys.
        let vars = super::undo::without_undo_keys(super::edits::without_racy_stamp(
            bounded_rows(
                self,
                "SELECT name,value FROM g_vvar WHERE checkout_id=?1 ORDER BY name",
                vec![Value::Text(checkout_id.clone())],
                7,
                width,
                work,
            )
            .await?,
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
        self.validate_recorded_tracking(checkout_id, selected, *generation, *pending, limits, work)
            .await?;
        self.check_journal_state(checkout_id, width, work).await?;
        self.check_undo_state(checkout_id, width, work).await?;
        Ok(history)
    }

    /// Verify recorded and newly added tracking rows against the selected full tree.
    ///
    /// Each file of the selected check-in must have the scope of its line: private
    /// for a private check-in, and shared for a check-in of the shared line.
    /// # Arguments
    /// * `checkout` - Sole independently authenticated checkout identity.
    /// * `selected` - Exact S or current L manifest.
    /// * `generation` - Exact private manifest count.
    /// * `pending` - Persisted mutation counter, bounded by reachable minimum steps.
    /// * `limits` - Complete finite inventory/path ceilings.
    /// * `work` - Shared operation allowance.
    /// # Returns
    /// Success for all recorded rows, some of them marked removed, plus zero-RID new
    /// additions and partial scopes.
    /// # Errors
    /// Rejects unsupported scalar/null fields, missing tree entries, orphan scopes,
    /// aliases, foreign rows, duplicate IDs, pending paths and exhausted bounds.
    pub(super) async fn validate_recorded_tracking(
        &mut self,
        checkout: &str,
        selected: &RecordedCommit,
        generation: i64,
        pending: i64,
        limits: AdmissionLimits,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        let bad=bounded_scalar(self,"SELECT EXISTS(SELECT 1 FROM g_vfile WHERE typeof(checkout_id)<>'text' OR checkout_id IS NOT ?1 OR typeof(id)<>'integer' OR id<=0 OR typeof(vid)<>'integer' OR vid<>?2 OR typeof(chnged)<>'integer' OR chnged<>0 OR typeof(deleted)<>'integer' OR deleted NOT IN(0,1) OR typeof(isexe)<>'integer' OR isexe NOT IN(0,1) OR typeof(islink)<>'integer' OR islink<>0 OR typeof(rid)<>'integer' OR rid<0 OR typeof(mrid)<>'integer' OR mrid<>rid OR typeof(mtime)<>'integer' OR typeof(pathname)<>'text' OR origname IS NOT NULL OR mhash IS NOT NULL)",vec![Value::Text(checkout.into()),Value::Integer(selected.rid)],work).await?;
        if bad != 0 {
            return Err(StorageError::state("recording unsupported tracked state"));
        }
        let rows = bounded_rows(
            self,
            "SELECT id,pathname,rid,isexe,deleted FROM g_vfile ORDER BY id",
            vec![],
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
        let mut any_removed = false;
        let by_path: BTreeMap<&str, &RecordedFile> = selected
            .files
            .iter()
            .map(|f| (f.path.as_str(), f))
            .collect();
        for (index, row) in rows.iter().enumerate() {
            let TrackedFacts {
                id,
                path,
                rid,
                mode,
                removed,
            } = tracked_facts(row)?;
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
        let scopes = self
            .read_path_scopes_budgeted(checkout, bounds, work)
            .await?;
        let new_paths = collect_pending_references(&rows, work)?;
        let scoped: BTreeMap<&str, super::path_scope::PathScope> =
            scopes.iter().map(|s| (s.path.as_str(), s.scope)).collect();
        let scoped_new = new_paths
            .iter()
            .any(|path| scoped.contains_key(path.as_str()));
        let minimum = if generation == 0 {
            i64::from(!rows.is_empty()) + i64::from(!scopes.is_empty())
        } else {
            generation
                .checked_add(2)
                .and_then(|n| n.checked_add(i64::from(!new_paths.is_empty())))
                .and_then(|n| n.checked_add(i64::from(scoped_new)))
                .and_then(|n| n.checked_add(i64::from(any_removed)))
                .ok_or_else(|| StorageError::state("recording minimum counter overflow"))?
        };
        // Before the first check-in, a checkout that tracks nothing has version 0. After
        // it, a commit that removed the last file leaves no row and a higher version.
        if pending < minimum || (generation == 0 && rows.is_empty() && pending != 0) {
            return Err(StorageError::state("recording pending counter unreachable"));
        }
        // Each file of a private check-in is private, and each file of a public one is
        // shared. The root has no file.
        let scope =
            if selected.files.is_empty() || self.artifact_is_private(&selected.hash, work).await? {
                super::path_scope::PathScope::Private
            } else {
                super::path_scope::PathScope::Shared
            };
        if selected
            .files
            .iter()
            .any(|file| scoped.get(file.path.as_str()) != Some(&scope))
        {
            return Err(StorageError::state(
                "recording historical private scope missing",
            ));
        }
        if bounded_scalar(self, "SELECT count(*) FROM g_pending_path", vec![], work).await? != 0 {
            return Err(StorageError::state(
                "recording pending-path authority unsupported",
            ));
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

    /// Install the exact native crosslinks for a newly inserted full manifest of either line.
    ///
    /// A check-in of the shared line gets one `plink` row, the `mlink` rows against its
    /// parent and the two tags that it inherits from the root, as Fossil's crosslink
    /// gives a trunk child.
    /// # Arguments
    /// * `history` - Privately authenticated complete previous history.
    /// * `projection` - Newly inserted manifest identity, its parse, which this method
    ///   takes and frees before the event row, and the complete file tree.
    /// * `limits` - Finite native/parser bounds.
    /// * `work` - Borrowed cumulative operation budget.
    /// # Returns
    /// Success after parent/file links, the removal links of the files that the
    /// manifest leaves out, three tag cards, event and leaf effects.
    /// # Errors
    /// Rejects an oversized tree before retention or writes, then rejects
    /// malformed canonical input, impossible prior state, other bounds or SQL errors.
    pub(super) async fn project_recording(
        &mut self,
        history: &RecordedHistory,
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
        // Keep only the U and C cards, without a copy, and free the manifest, so the
        // event row holds the one copy of a long comment.
        let (actor, comment) = artifact.into_user_and_comment();
        let previous = history.commits.last().unwrap_or(&history.shared);
        // A later private check-in names the root as its second parent. A check-in of
        // the shared line names only its parent.
        let merge = history.kind == LineKind::Private && !history.commits.is_empty();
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
        if merge {
            self.recording_execute(
                "INSERT INTO plink(pid,cid,isprim,mtime,baseid) VALUES(?1,?2,0,?3,NULL)",
                vec![
                    Value::Integer(history.shared.rid),
                    Value::Integer(rid),
                    Value::Real(julian),
                ],
                work,
            )
            .await?;
        }
        let before: BTreeMap<&str, &RecordedFile> = previous
            .files
            .iter()
            .map(|f| (f.path.as_str(), f))
            .collect();
        for file in files {
            self.recording_execute(
                "INSERT OR IGNORE INTO filename(name) VALUES(?1)",
                vec![Value::Text(file.path.clone())],
                work,
            )
            .await?;
            let fnid = bounded_scalar(
                self,
                "SELECT fnid FROM filename WHERE name=?1",
                vec![Value::Text(file.path.clone())],
                work,
            )
            .await?;
            let old = before.get(file.path.as_str()).copied();
            if old.is_none_or(|old| old.rid != file.rid || old.mode != file.mode) {
                self.recording_execute("INSERT INTO mlink(mid,fid,pmid,pid,fnid,pfnid,mperm,isaux) VALUES(?1,?2,?3,?4,?5,0,?6,0)",vec![Value::Integer(rid),Value::Integer(file.rid),Value::Integer(previous.rid),Value::Integer(old.map_or(0,|old|old.rid)),Value::Integer(fnid),Value::Integer(file.mode)],work).await?;
                if merge {
                    self.recording_execute("INSERT INTO mlink(mid,fid,pmid,pid,fnid,pfnid,mperm,isaux) VALUES(?1,?2,?3,0,?4,0,?5,1)",vec![Value::Integer(rid),Value::Integer(file.rid),Value::Integer(history.shared.rid),Value::Integer(fnid),Value::Integer(file.mode)],work).await?;
                }
                // Native commit queues changed file identities even when a complete
                // existing blob is reused; classification and rcvid remain untouched.
                self.recording_execute(
                    "INSERT OR IGNORE INTO unsent(rid) VALUES(?1)",
                    vec![Value::Integer(file.rid)],
                    work,
                )
                .await?;
            }
        }
        // Fossil manifest.c add_mlink: each file of the primary parent that the new
        // check-in leaves out gets one row with fid=0 and mperm=0.
        let kept: BTreeSet<&str> = files.iter().map(|f| f.path.as_str()).collect();
        for old in previous
            .files
            .iter()
            .filter(|old| !kept.contains(old.path.as_str()))
        {
            let fnid = bounded_scalar(
                self,
                "SELECT fnid FROM filename WHERE name=?1",
                vec![Value::Text(old.path.clone())],
                work,
            )
            .await?;
            self.recording_execute(
                "INSERT INTO mlink(mid,fid,pmid,pid,fnid,pfnid,mperm,isaux) VALUES(?1,0,?2,?3,?4,0,0,0)",
                vec![
                    Value::Integer(rid),
                    Value::Integer(previous.rid),
                    Value::Integer(old.rid),
                    Value::Integer(fnid),
                ],
                work,
            )
            .await?;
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
        if history.kind == LineKind::Shared {
            // Fossil's crosslink gives a trunk child with no T card the two tags of the
            // root, inherited: no source, the root as origin and the date of the root.
            for (id, value) in [(8, Value::Text("trunk".into())), (12, Value::Null)] {
                self.recording_execute("INSERT INTO tagxref(tagid,tagtype,srcid,origid,value,mtime,rid) VALUES(?1,2,0,?2,?3,?4,?5)",vec![Value::Integer(id),Value::Integer(history.shared.rid),value,Value::Real(history.shared.julian),Value::Integer(rid)],work).await?;
            }
            // The first check-in of the shared line follows the root on its branch, so
            // the root is no longer a leaf.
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
            return Ok(());
        }
        self.recording_execute(
            "INSERT OR IGNORE INTO tag(tagname) VALUES(?1)",
            vec![Value::Text(format!("sym-{}", history.branch))],
            work,
        )
        .await?;
        let tag = bounded_scalar(
            self,
            "SELECT tagid FROM tag WHERE tagname=?1",
            vec![Value::Text(format!("sym-{}", history.branch))],
            work,
        )
        .await?;
        // Issues may hold lower tag IDs. The post-state admission checks this ID.
        for (id, type_, value) in [
            (8, 2, Value::Text(history.branch.clone())),
            (12, 0, Value::Null),
            (tag, 2, Value::Null),
        ] {
            self.recording_execute("INSERT INTO tagxref(tagid,tagtype,srcid,origid,value,mtime,rid) VALUES(?1,?2,?3,?3,?4,?5,?3)",vec![Value::Integer(id),Value::Integer(type_),Value::Integer(rid),value,Value::Real(julian)],work).await?;
        }
        if previous.rid != history.shared.rid {
            self.recording_execute(
                "DELETE FROM leaf WHERE rid=?1",
                vec![Value::Integer(previous.rid)],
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
        Some(b"l") => Err(StorageError::unsupported(format!(
            "the version holds the symlink {path:?}, and Gossil does not support symlinks"
        ))),
        _ => Err(StorageError::state("recording file mode")),
    }
}

#[cfg(test)]
/// Check exact provider scalars and the historical fingerprint algorithm.
mod controls {
    use super::*;
    use crate::storage::{InitializeOptions, Limits, LocalOwnerRepository};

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
        let branch = format!("gossil-private/{}", "2".repeat(40));
        let private = build_private_manifest(
            &PrivateManifestSpec {
                parents: PrivateParents::First {
                    shared: ManifestParent {
                        hash: &empty_hash,
                        date: b"2026-11-20T00:00:00",
                    },
                },
                files: &[ManifestFile {
                    path: "a",
                    hash: &hash,
                    mode: 0,
                }],
                actor: b"Owner",
                comment: b"private",
                date: b"2026-11-20T00:00:01",
                branch: &branch,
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
        use crate::storage::{
            PathScope, PathScopeSelection, PrivateRecordingRequest, TrackingLimits,
        };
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
        view = owner
            .select_path_scopes(
                "work",
                &view,
                &["big", "small"].map(|path| PathScopeSelection {
                    path: path.into(),
                    scope: PathScope::Private,
                }),
                b,
                tracking,
            )
            .await
            .unwrap();
        // Run the whole proof of `verify` on the chain, and give its decoded bytes.
        async fn decoded(
            owner: &mut LocalOwnerRepository,
            b: AdmissionLimits,
        ) -> Result<u64, String> {
            let shared = owner.checkout_view("work", b).await.unwrap().shared_head;
            let mut tx = owner.store.begin_write().await.unwrap();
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
                        hash_every_file: false,
                        expected: &view,
                        paths: &["big", "small"],
                        scope: PathScope::Private,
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

    #[tokio::test]
    /// Unsupported pending authority is refused at the private selected-history boundary.
    /// # Arguments
    /// No arguments.
    /// # Returns
    /// Unit after real selected history, native remove-row types and complete rollback.
    /// # Panics
    /// Panics on an admitted pending row, wrong guard, mutation or failed restored reopen.
    async fn selected_tracking_refuses_pending_authority_without_repair() {
        use crate::storage::{
            PathScope, PathScopeSelection, PrivateRecordingRequest, TrackingLimits,
        };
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
        let mut owner = initialized(&repo).await;
        let b = bounds();
        let tracking = TrackingLimits {
            paths: 8,
            path_bytes: 4096,
            components: 32,
            retained_bytes: 1 << 20,
            io_buffer_bytes: 1024,
        };
        let view = owner.register_checkout("work", &root, b).await.unwrap();
        let view = owner
            .add_files("work", &["a"], &view, b, tracking)
            .await
            .unwrap();
        let view = owner
            .select_path_scopes(
                "work",
                &view,
                &[PathScopeSelection {
                    path: "a".into(),
                    scope: PathScope::Private,
                }],
                b,
                tracking,
            )
            .await
            .unwrap();
        owner
            .commit_private_tracked_files(
                "work",
                PrivateRecordingRequest {
                    hash_every_file: false,
                    expected: &view,
                    paths: &["a"],
                    scope: PathScope::Private,
                    actor: b"Owner",
                    comment: b"selected",
                    date: b"2026-11-20T00:00:01",
                },
                b,
                tracking,
            )
            .await
            .unwrap();
        let view = owner.checkout_view("work", b).await.unwrap();
        let mut tx = owner.store.begin_write().await.unwrap();
        let original = snapshot_tables(&mut tx).await;
        let mut work = Budget::new(b.content).unwrap();
        let mut parse = ParseWork::new(b.parser).unwrap();
        let history = tx
            .validate_recorded_history(
                &owner.principal,
                &view.shared_head,
                b,
                &mut work,
                &mut parse,
            )
            .await
            .unwrap();
        let selected = history
            .commits
            .last()
            .expect("real selected private commit");
        assert_eq!(selected.files.len(), 1);
        let generation = i64::try_from(view.generation).unwrap();
        let pending = i64::try_from(view.pending_version).unwrap();
        tx.validate_recorded_tracking("work", selected, generation, pending, b, &mut work)
            .await
            .unwrap();
        assert_eq!(
            tx.query("SELECT count(*) FROM g_pending_path")
                .await
                .unwrap(),
            vec![vec![Value::Integer(0)]]
        );
        // This schema-valid row is deliberately outside the admitted producer family.
        tx.execute("INSERT INTO g_pending_path(checkout_id,path,action,selected_hash,selected_mode,selected_scope,old_path) VALUES('work','a','remove',NULL,NULL,'private',NULL)").await.unwrap();
        assert_eq!(tx.query("SELECT checkout_id,path,action,typeof(selected_hash),typeof(selected_mode),selected_scope,typeof(old_path) FROM g_pending_path").await.unwrap(), vec![vec![
            Value::Text("work".into()), Value::Text("a".into()), Value::Text("remove".into()),
            Value::Text("null".into()), Value::Text("null".into()), Value::Text("private".into()), Value::Text("null".into()),
        ]]);
        let unsupported = snapshot_tables(&mut tx).await;
        refuses(
            tx.validate_recorded_tracking("work", selected, generation, pending, b, &mut work)
                .await,
            "recording pending-path authority unsupported",
        );
        assert_eq!(snapshot_tables(&mut tx).await, unsupported);
        tx.rollback().await.unwrap();
        let mut tx = owner.store.begin_write().await.unwrap();
        assert_eq!(snapshot_tables(&mut tx).await, original);
        tx.rollback().await.unwrap();
        drop(owner);
        let mut reopened = LocalOwnerRepository::open(&repo, b).await.unwrap();
        assert_eq!(reopened.checkout_view("work", b).await.unwrap(), view);
        assert_eq!(std::fs::read(root.join("a")).unwrap(), b"payload");
        assert_eq!(
            std::fs::metadata(root.join("a"))
                .unwrap()
                .permissions()
                .mode(),
            mode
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
                "UPDATE g_checkout SET combined_head=?1 WHERE checkout_id='work' AND combined_head=?2",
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

    /// Run one independent replay trial and verify its complete fixture remains unchanged.
    /// # Arguments
    /// * `owner` - Retained fixture owner; this private control does not reuse its admission proof.
    /// * `shared` - Original unchanged immutable-root identity from the real fixture.
    /// * `decoded` - Fresh trial's finite cumulative decoded allowance.
    /// * `snapshot` - Complete intentionally chronology-invalid fixture table values.
    /// # Returns
    /// True only when replay reaches the exact chronology refusal after its reservation.
    /// # Panics
    /// Panics on any other failure, accepted history or persistent fixture mutation.
    async fn replay_reaches_date_guard(
        owner: &mut LocalOwnerRepository,
        shared: &str,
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
        let mut work = Budget::new(limits.content).unwrap();
        let mut parse = ParseWork::new(limits.parser).unwrap();
        let result = tx
            .validate_recorded_history(&owner.principal, shared, limits, &mut work, &mut parse)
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
        use crate::storage::{
            PathScope, PathScopeSelection, PrivateRecordingRequest, TrackingLimits,
        };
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
        let view = owner
            .select_path_scopes(
                "work",
                &view,
                &[PathScopeSelection {
                    path: "a".into(),
                    scope: PathScope::Private,
                }],
                b,
                tracking,
            )
            .await
            .unwrap();
        owner
            .commit_private_tracked_files(
                "work",
                PrivateRecordingRequest {
                    hash_every_file: false,
                    expected: &view,
                    paths: &["a"],
                    scope: PathScope::Private,
                    actor: b"Owner",
                    comment: b"replay",
                    date: b"2026-11-20T00:00:01",
                },
                b,
                tracking,
            )
            .await
            .unwrap();
        let view = owner.checkout_view("work", b).await.unwrap();
        let original_name = view
            .combined_head
            .as_ref()
            .expect("real private selection")
            .clone();
        let mut tx = owner.store.begin_write().await.unwrap();
        let original = snapshot_tables(&mut tx).await;
        let history = tx
            .validate_recorded_history(
                &owner.principal,
                &view.shared_head,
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
        let root_date = std::str::from_utf8(&history.shared.date).unwrap();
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
        assert_eq!(artifact.date(), Some(history.shared.julian));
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
            history.shared.julian,
        )
        .await;
        let unsupported = snapshot_tables(&mut tx).await;
        tx.commit().await.unwrap();
        let mut low = 1;
        let mut high = b.content.max_total_decoded_bytes;
        assert!(!replay_reaches_date_guard(&mut owner, &view.shared_head, low, &unsupported).await);
        assert!(replay_reaches_date_guard(&mut owner, &view.shared_head, high, &unsupported).await);
        // Each midpoint is a separate transaction and operation, never a reset ledger.
        while high - low > 1 {
            let middle = low + (high - low) / 2;
            if replay_reaches_date_guard(&mut owner, &view.shared_head, middle, &unsupported).await
            {
                high = middle;
            } else {
                low = middle;
            }
        }
        assert_eq!(low + 1, high);
        assert!(
            !replay_reaches_date_guard(&mut owner, &view.shared_head, high - 1, &unsupported).await
        );
        assert!(replay_reaches_date_guard(&mut owner, &view.shared_head, high, &unsupported).await);
        assert!(
            replay_reaches_date_guard(&mut owner, &view.shared_head, high + 1, &unsupported).await
        );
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
    /// Pending reference collection preserves order, borrowing and every-row cumulative charges.
    /// # Arguments
    /// No arguments.
    /// # Returns
    /// Unit after mixed, recorded-only, empty and exhausted-work controls.
    /// # Panics
    /// Panics on changed membership, cloned names or reset/omitted accounting.
    fn pending_references_keep_order_and_share_the_ledger() {
        let rows = vec![
            vec![
                Value::Integer(1),
                Value::Text("recorded".into()),
                Value::Integer(4),
                Value::Integer(0),
                Value::Integer(0),
            ],
            vec![
                Value::Integer(2),
                Value::Text("z-new".into()),
                Value::Integer(0),
                Value::Integer(0),
                Value::Integer(0),
            ],
            vec![
                Value::Integer(3),
                Value::Text("a-new".into()),
                Value::Integer(0),
                Value::Integer(1),
                Value::Integer(0),
            ],
        ];
        for row in &rows {
            tracked_facts(row).unwrap();
        }
        let budget = |total| {
            Budget::new(Limits {
                max_total_decoded_bytes: total,
                ..bounds().content
            })
            .unwrap()
        };
        let references = collect_pending_references(&rows, &mut budget(1024)).unwrap();
        assert_eq!(
            references.iter().map(|s| s.as_str()).collect::<Vec<_>>(),
            ["z-new", "a-new"]
        );
        assert!(std::ptr::eq(references[0], rows[1][1].as_text().unwrap()));
        assert!(std::ptr::eq(references[1], rows[2][1].as_text().unwrap()));
        let threshold = (1..=1024)
            .find(|total| collect_pending_references(&rows, &mut budget(*total)).is_ok())
            .unwrap();
        let mut recorded = rows.clone();
        for row in &mut recorded {
            row[2] = Value::Integer(4);
        }
        let mut work = budget(threshold * 2 - 1);
        assert!(
            collect_pending_references(&recorded, &mut work)
                .unwrap()
                .is_empty()
        );
        refuses(
            collect_pending_references(&rows, &mut work),
            "total decoded content limit",
        );
        let mut work = budget(threshold);
        assert!(
            collect_pending_references(&[], &mut work)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            collect_pending_references(&rows, &mut work).unwrap(),
            references
        );
        let mut work = budget(threshold);
        work.charge_decoded((threshold - 1) as usize).unwrap();
        refuses(
            collect_pending_references(&rows, &mut work),
            "total decoded content limit",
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
    /// Positive native IDs and canonical replicas never accept SQL affinity coercion.
    /// # Arguments
    /// No arguments.
    /// # Returns
    /// Unit after exact identity and grammar controls.
    /// # Panics
    /// Panics on an accepted invalid identity or a rejected valid boundary.
    fn content_and_replica_decoders_are_exact() {
        assert_eq!(
            content_identity(&[vec![Value::Integer(1), Value::Integer(1)]]).unwrap(),
            (1, 1)
        );
        for rows in [vec![], vec![vec![], vec![]]] {
            refuses(
                content_identity(&rows),
                "recording full content unavailable",
            );
            refuses(replica_identity(&rows), "recording replica missing");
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
        for row in [vec![], vec![Value::Null], vec![Value::Blob(vec![b'a'; 40])]] {
            refuses(replica_identity(&[row]), "recording replica type");
        }
        let valid = vec![vec![Value::Text(
            "0123456789abcdef0123456789abcdef01234567".into(),
        )]];
        assert_eq!(replica_identity(&valid).unwrap().len(), 40);
        for name in [
            "a".repeat(39),
            "a".repeat(41),
            "A".repeat(40),
            "g".repeat(40),
            "\0".repeat(40),
        ] {
            refuses(
                replica_identity(&[vec![Value::Text(name)]]),
                "recording replica grammar",
            );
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
                    scope: crate::storage::PathScope::Private,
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
                        scope: crate::storage::PathScope::Private,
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
