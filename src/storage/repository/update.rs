//! Move the checkout to another version of the private or the shared line, and write
//! its files.
//!
//! `gos v update` and `gos v checkout` share this engine. It never loses an
//! uncommitted edit or an untracked file. It refuses a checkout with an edit, and an
//! untracked entry where the version puts a file, before it writes anything.
//!
//! The engine writes in the order of the checkout amendment:
//!
//! 1. One write transaction checks the checkout and builds the plan. It writes the
//!    journal, the new `g_vfile` rows, the scopes, the `g_vvar` rows and the new
//!    heads. It adds 1 to the generation and to the pending version, sets the
//!    checkout to `recovering`, and commits.
//! 2. A second write transaction holds the write lock while it writes the files
//!    through the held root descriptor. It removes files first, then writes each
//!    file through a temporary file, a sync and a rename.
//! 3. The same transaction stores the size and time of each written file, deletes
//!    the journal, sets the checkout to `ready`, and commits.
//!
//! The second step is also the recovery. A crash after the first step leaves the
//! journal, and the next write command runs the second step again. It checks each
//! path against the state before and the state after, so it can run any number of
//! times. When a path holds bytes of neither state, it changes nothing at that path,
//! sets the checkout to `blocked`, and names the path. The next write command tries
//! again.
//!
//! ## Recommendations
//! Keep the plan and the writes in separate transactions, and keep every write
//! behind a check of the state that it replaces.
use super::recorded_history::{Reach, RecordedCommit, RecordedFile, bounded_rows, bounded_scalar};
use super::tracking::capture::write::{self, Installed, LeafKind, OnDisk, Seen};
use super::tracking::{TrackingLimits, capture};
pub(super) use super::undo::UndoNote;
use super::{
    AdmissionLimits, CheckoutView, LocalOwnerRepository, StorageError, TrackedChange, TrackedState,
};
use crate::storage::{WriteTransaction, content::Budget};
use libsql::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Which command runs the engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaterializeKind {
    /// `gos v update`: without a version it selects the tip, and at the same version
    /// it writes each missing file again.
    Update,
    /// `gos v checkout`: it needs a version, and at the same version it does nothing,
    /// as `fossil checkout` does.
    Checkout,
    /// The first update of `gos v open`: without a version it selects the tip of
    /// `trunk`, and it never carries the private files of the private line, so a new
    /// checkout holds the shared files alone unless VERSION names a private check-in.
    /// It clears the saved state of undo, as `fossil open` does.
    Open,
}

/// One request to move the checkout.
pub struct UpdateRequest<'a> {
    /// The checkout view that the caller admitted.
    pub expected: &'a CheckoutView,
    /// The version name, or `None` for the tip.
    pub version: Option<&'a str>,
    /// The command.
    pub kind: MaterializeKind,
    /// `-n`/`--dry-run`: build the plan, report it, and change nothing.
    pub dry_run: bool,
    /// The command line after the group name, which `undo -n` prints.
    pub command: &'a str,
    /// Holds the full hash of the target, which the update writes once the plan is
    /// stored. A later failure leaves the journal, so a retry must name this version
    /// and not `prev` or `next` again. Those names would then count from the version
    /// that the journal reaches.
    pub planned: &'a std::sync::Mutex<Option<String>>,
}

/// What a move does to one path, with the line that Fossil prints for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileAction {
    /// `ADD`: the target adds the file.
    Add,
    /// `UPDATE`: the target changes the file, or the file is missing.
    Update,
    /// `REMOVE`: the target drops the file.
    Remove,
    /// `UNCHANGED`, printed only with `-v`, when the bytes stay. A change of the
    /// executable bit alone prints this line too, as in Fossil.
    Unchanged,
}

impl FileAction {
    /// Give the word that Fossil prints.
    /// # Returns
    /// `ADD`, `UPDATE`, `REMOVE` or `UNCHANGED`.
    pub fn word(self) -> &'static str {
        match self {
            Self::Add => "ADD",
            Self::Update => "UPDATE",
            Self::Remove => "REMOVE",
            Self::Unchanged => "UNCHANGED",
        }
    }
}

/// One path of a move.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChange {
    /// The path.
    pub path: String,
    /// What the move does to it.
    pub action: FileAction,
}

/// A version, as the summary of a move names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionStamp {
    /// The full hash.
    pub hash: String,
    /// The date of the check-in, as `YYYY-MM-DD HH:MM:SS UTC`, or empty when unknown.
    pub date: String,
}

/// The result of a move.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateOutcome {
    /// The version that the checkout was at.
    pub from: VersionStamp,
    /// The version that the checkout is at now, or would be after a dry run.
    pub to: VersionStamp,
    /// Each path of both trees, in path order, with its action.
    pub changes: Vec<FileChange>,
    /// The count of paths whose line is not `UNCHANGED`, Fossil's `nUpdate`.
    pub modified: usize,
    /// The paths of the target tree, in path order.
    pub tree: Vec<String>,
    /// Whether the command wrote anything.
    pub wrote: bool,
    /// Whether `undo` can take the move back.
    pub undo: UndoNote,
    /// The checkout after the command.
    pub view: CheckoutView,
}

/// The state of a path before or after a move, as the journal stores it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum State {
    /// Nothing is at the path.
    Absent,
    /// A directory that the move removes, because the target puts a file there.
    Directory,
    /// A regular file with this native name and executable flag.
    Regular(String, i64),
}

impl State {
    /// Give the kind, hash and mode columns of `g_journal_file`.
    /// # Returns
    /// The three values.
    pub(super) fn columns(&self) -> (Value, Value, Value) {
        match self {
            Self::Absent => (Value::Text("absent".into()), Value::Null, Value::Null),
            Self::Directory => (Value::Text("directory".into()), Value::Null, Value::Null),
            Self::Regular(hash, mode) => (
                Value::Text("regular".into()),
                Value::Text(hash.clone()),
                Value::Integer(*mode),
            ),
        }
    }

    /// Read the kind, hash and mode columns of `g_journal_file`.
    /// # Arguments
    /// * `kind` - The kind column.
    /// * `hash` - The hash column.
    /// * `mode` - The mode column.
    /// # Returns
    /// The state.
    /// # Errors
    /// Refuses a symlink and malformed columns.
    fn read(kind: &Value, hash: &Value, mode: &Value) -> Result<Self, StorageError> {
        let state = match (kind, hash, mode) {
            (Value::Text(kind), Value::Null, Value::Null) if kind == "absent" => Some(Self::Absent),
            (Value::Text(kind), Value::Null, Value::Null) if kind == "directory" => {
                Some(Self::Directory)
            }
            (Value::Text(kind), Value::Text(hash), Value::Integer(mode @ (0 | 1)))
                if kind == "regular" =>
            {
                Some(Self::Regular(hash.clone(), *mode))
            }
            _ => None,
        };
        state.ok_or(StorageError::state(JOURNAL_ROW))
    }
}

/// The refusal of a journal row of the wrong shape.
const JOURNAL_ROW: &str = "malformed update journal row";
/// The refusal of a journal of the wrong shape.
const JOURNAL: &str = "malformed update journal";

/// Refuse with a state error when a condition does not hold.
/// # Arguments
/// * `holds` - The condition.
/// * `message` - The refusal.
/// # Returns
/// Success when the condition holds.
/// # Errors
/// Gives the refusal otherwise.
pub(super) fn ensure(holds: bool, message: &str) -> Result<(), StorageError> {
    if holds {
        Ok(())
    } else {
        Err(StorageError::state(message))
    }
}

/// Give the conversion of an error into a refusal that keeps it as its cause.
/// # Arguments
/// * `message` - The refusal.
/// # Returns
/// The conversion.
pub(super) fn because<E: std::error::Error + Send + Sync + 'static>(
    message: &str,
) -> impl FnOnce(E) -> StorageError + '_ {
    move |error| StorageError::caused(message, error)
}

/// Read a value as text, stored as text or as a blob of UTF-8.
/// # Arguments
/// * `value` - The value.
/// * `message` - The refusal of a value of another kind.
/// # Returns
/// The text.
/// # Errors
/// Refuses another kind and bytes that are not UTF-8.
pub(super) fn text_value(value: &Value, message: &str) -> Result<String, StorageError> {
    match value {
        Value::Text(text) => Ok(text.clone()),
        Value::Blob(bytes) => String::from_utf8(bytes.clone()).map_err(because(message)),
        _ => Err(StorageError::state(message)),
    }
}

/// Read a value as an integer.
/// # Arguments
/// * `value` - The value.
/// * `message` - The refusal of a value of another kind.
/// # Returns
/// The integer.
/// # Errors
/// Refuses another kind.
pub(super) fn integer_value(value: &Value, message: &str) -> Result<i64, StorageError> {
    match value {
        Value::Integer(value) => Ok(*value),
        _ => Err(StorageError::state(message)),
    }
}

/// Read a value as bytes.
/// # Arguments
/// * `value` - The value.
/// * `message` - The refusal of a value of another kind.
/// # Returns
/// The bytes.
/// # Errors
/// Refuses a value that is not a blob.
pub(super) fn blob_value(value: &Value, message: &str) -> Result<Vec<u8>, StorageError> {
    match value {
        Value::Blob(bytes) => Ok(bytes.clone()),
        _ => Err(StorageError::state(message)),
    }
}

/// Give the values of a row that must have a count of columns.
/// # Arguments
/// * `row` - The row.
/// * `message` - The refusal of another count.
/// # Returns
/// The values.
/// # Errors
/// Refuses another count.
pub(super) fn columns<'a, const N: usize>(
    row: &'a [Value],
    message: &str,
) -> Result<&'a [Value; N], StorageError> {
    row.try_into().ok().ok_or(StorageError::state(message))
}

/// Give the one row of a query that gives at most one.
/// # Arguments
/// * `rows` - The rows.
/// * `message` - The refusal of more rows.
/// # Returns
/// The row, or `None`.
/// # Errors
/// Refuses two or more rows.
pub(super) fn at_most_one<'a>(
    rows: &'a [Vec<Value>],
    message: &str,
) -> Result<Option<&'a [Value]>, StorageError> {
    match rows {
        [] => Ok(None),
        [row] => Ok(Some(row)),
        _ => Err(StorageError::state(message)),
    }
}

/// Give the one row of a query that gives exactly one.
/// # Arguments
/// * `rows` - The rows.
/// * `message` - The refusal of another count.
/// # Returns
/// The row.
/// # Errors
/// Refuses no row and two or more rows.
pub(super) fn exactly_one<'a>(
    rows: &'a [Vec<Value>],
    message: &str,
) -> Result<&'a [Value], StorageError> {
    at_most_one(rows, message)?.ok_or(StorageError::state(message))
}

/// Give the one text value of a query that gives exactly one row of one column.
/// # Arguments
/// * `rows` - The rows.
/// * `message` - The refusal of another shape.
/// # Returns
/// The text.
/// # Errors
/// Refuses another count of rows or columns, and a value that is not text.
pub(super) fn one_text(rows: &[Vec<Value>], message: &str) -> Result<String, StorageError> {
    let [value] = columns(exactly_one(rows, message)?, message)?;
    text_value(value, message)
}

/// One row of the journal, with a path, its state before the move and its state after.
#[derive(Clone, Debug)]
pub(super) struct Step {
    /// The path.
    pub(super) path: String,
    /// The state that the plan saw.
    pub(super) before: State,
    /// The state that the move leaves.
    pub(super) after: State,
}

/// The facts of each untracked file that the plan hashed and adopted, and its hash, by
/// path. The writes trust a file that still has these facts, and hash any other.
/// Status's rule finds the edits of the tracked files, so they have no hint.
pub(super) type Hints = BTreeMap<String, (Seen, String)>;

use super::version_name::{self, NAMES, Name, NameScope};

/// The way out of a checkout with an edit.
const EDITS: &str = "Commit the edits with gos v commit, or drop each one with gos v revert --path PATH, which gos v undo can take back, then run the command again.";

/// The way out of a checkout with a change of the scope of a recorded file.
pub(super) const MOVES: &str = "Record each change of scope with gos v commit --scope shared, or drop it with gos v scope and the scope before the arrow, then run the command again.";

/// The way out of a checkout at a check-in W of a private branch with a change of the
/// scope of a recorded file. A plain commit on the branch records the change, and a
/// shared commit there is refused.
pub(super) const BRANCH_MOVES: &str = "Record each change of scope with gos v commit, which records it on the private branch, or drop it with gos v scope and the scope before the arrow, then run the command again.";

/// Give the refusal of a command that would lose an edit or a change of scope.
/// # Arguments
/// * `edits` - One line for each edit, which may be none.
/// * `moves` - Each change of the scope of a recorded file, which may be none, and
///   the way out of them, such as [`MOVES`].
/// # Returns
/// The message: one line for each edit, then one `SCOPE` line for each change of
/// scope, then the way out of each kind.
pub(super) fn unsaved(edits: &[String], moves: (&[super::path_scope::ScopeMove], &str)) -> String {
    let (moves, way_out) = moves;
    let mut lines: Vec<String> = edits.to_vec();
    lines.extend(moves.iter().map(|change| {
        format!(
            "  SCOPE    {} ({}>{})",
            change.path,
            change.recorded.token(),
            change.chosen.token()
        )
    }));
    let mut message = format!(
        "there are unsaved changes in the current check-out:\n{}",
        lines.join("\n")
    );
    if !edits.is_empty() {
        message.push_str(&format!("\n{EDITS}"));
    }
    if !moves.is_empty() {
        message.push_str(&format!("\n{way_out}"));
    }
    message
}

/// One version of the two lines of check-ins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LineVersion {
    /// The RID.
    pub(super) rid: i64,
    /// The full hash.
    pub(super) hash: String,
    /// The index of its first parent, which `prev` selects.
    pub(super) prev: Option<usize>,
    /// The index of the next version of its line, which `next` selects.
    pub(super) next: Option<usize>,
    /// For a check-in of a private branch, the index of the leaf of its line, which
    /// plain `update` selects.
    pub(super) branch_tip: Option<usize>,
}

/// What a name selects before a branch or tag name is looked up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Selected<'a> {
    /// The index of the version on the lines.
    Index(usize),
    /// A branch or tag name, which [`Line::select`] looks up.
    Symbol {
        /// The name, without its prefix.
        name: &'a str,
        /// The scope of its prefix.
        scope: NameScope,
    },
    /// A hexadecimal name that is the prefix of no version. As in Fossil's `name.c`,
    /// [`Line::select`] then reads it as a branch or tag name, and gives the refusal of
    /// the hash when no check-in has that name.
    Unmatched {
        /// The name.
        name: &'a str,
        /// The refusal of the hash.
        error: String,
    },
}

#[cfg(test)]
impl Selected<'_> {
    /// Give the index of a selected version, or `None` for a name to look up.
    fn index(&self) -> Option<usize> {
        match self {
            Self::Index(index) => Some(*index),
            _ => None,
        }
    }
}

/// Pick the version that a keyword or a hash selects on the two lines of check-ins.
/// # Arguments
/// * `name` - The name, or `None` for the tip.
/// * `line` - The versions, which are the private line newest first, then the shared
///   line newest first, then the shared root. The first is the tip.
/// * `current` - The index of the version that the checkout is at.
/// * `trunk` - The index of the tip of the shared line, or of the root when the shared
///   line has no check-in.
/// # Returns
/// The index of the selected version, or the branch or tag name to look up.
/// # Errors
/// Refuses `prev` at the root, `next` at the tip, a hash prefix of no version or of
/// two, and the refusals of [`version_name::parse`].
pub(super) fn select<'a>(
    name: Option<&'a str>,
    line: &[LineVersion],
    current: usize,
    trunk: usize,
) -> Result<Selected<'a>, StorageError> {
    // Plain `update` stays on the private branch of the checkout, at its leaf, and
    // otherwise goes to the tip.
    let Some(name) = name else {
        return Ok(Selected::Index(
            line.get(current)
                .and_then(|version| version.branch_tip)
                .unwrap_or(0),
        ));
    };
    let prefix = match version_name::parse(name)? {
        Name::Tip => return Ok(Selected::Index(0)),
        Name::Trunk => return Ok(Selected::Index(trunk)),
        Name::Current => return Ok(Selected::Index(current)),
        Name::Prev => {
            return line
                .get(current)
                .and_then(|version| version.prev)
                .map(Selected::Index)
                .ok_or_else(|| {
                    StorageError::state(
                        "the checkout is at the shared root, which has no previous version",
                    )
                });
        }
        Name::Next => {
            return line
                .get(current)
                .and_then(|version| version.next)
                .map(Selected::Index)
                .ok_or_else(|| {
                    StorageError::state(
                        "the checkout is at the tip of its line, which has no next version",
                    )
                });
        }
        Name::Symbol { name, scope } => return Ok(Selected::Symbol { name, scope }),
        Name::Dated(name) => {
            return Ok(Selected::Unmatched {
                name,
                error: String::new(),
            });
        }
        Name::Hash(prefix) => prefix,
    };
    let found: Vec<usize> = line
        .iter()
        .enumerate()
        .filter(|(_, version)| version.hash.starts_with(&prefix))
        .map(|(index, _)| index)
        .collect();
    match found.as_slice() {
        [index] => Ok(Selected::Index(*index)),
        [] => Ok(Selected::Unmatched {
            name,
            error: format!("no version of the line of this checkout matches {name:?}. {NAMES}"),
        }),
        _ => Err(StorageError::state(format!(
            "the prefix {name:?} names {} versions; give more digits",
            found.len()
        ))),
    }
}

/// Find the position of a check-in that a name selects on the lines.
/// # Arguments
/// * `versions` - The versions of the lines.
/// * `name` - The name, for the refusal.
/// * `hash` - The hash of the check-in.
/// # Returns
/// The index of the version.
/// # Errors
/// Refuses a check-in that is not on a line of this checkout.
fn position(versions: &[LineVersion], name: &str, hash: &str) -> Result<usize, StorageError> {
    versions
        .iter()
        .position(|version| version.hash == hash)
        .ok_or_else(|| {
            StorageError::state(format!(
                "the name {name:?} selects check-in {hash}, which is not on a line of this checkout"
            ))
        })
}

/// Name the temporary file of a path, which a recovery finds again.
///
/// The name is `.gossil-tmp-` and 16 hexadecimal digits of the SHA3-256 of the
/// operation and the path, in the directory of the path.
/// # Arguments
/// * `operation` - The operation ID of the journal.
/// * `path` - The path.
/// # Returns
/// The name.
/// # Errors
/// Refuses a name with NUL, which cannot happen.
fn temp_name(operation: &str, path: &str) -> Result<std::ffi::CString, StorageError> {
    let mut hash = crate::content_hash::Sha3_256::new();
    hash.update(b"gossil-checkout-temp-v1\0");
    hash.update(operation.as_bytes());
    hash.update(b"\0");
    hash.update(path.as_bytes());
    let digest = hash.finish();
    std::ffi::CString::new(format!(".gossil-tmp-{}", &digest[..16]))
        .map_err(because("temporary name"))
}

/// Say whether a path of a version is one that the update never writes.
///
/// The reserved paths of TRACK-04 are `.gossil` in any case at any depth, and the
/// Fossil names `_FOSSIL_` and `.fslckout`, with their SQLite suffixes. The plan
/// finds the database and its sidecars by the identity of their directory when it
/// looks at each path.
/// # Arguments
/// * `path` - The path.
/// # Returns
/// Whether the path is reserved.
fn reserved(path: &str) -> bool {
    path.split('/').enumerate().any(|(index, name)| {
        name.eq_ignore_ascii_case(".gossil")
            || capture::fossil_reserved(name.as_bytes(), index == 0)
    })
}

/// Find two paths of a tree that differ only in ASCII case, or of which one is a
/// directory of the other in another case.
/// # Arguments
/// * `paths` - The paths of the tree.
/// # Returns
/// The first such path, or `None`.
fn case_alias<'a>(paths: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let mut names = BTreeSet::new();
    for path in paths {
        let folded = path.to_ascii_lowercase();
        if super::tracking::folded_alias(&names, &folded) {
            return Some(path);
        }
        names.insert(folded);
    }
    None
}

/// Say whether the file system of the checkout ignores case, so that the plan
/// refuses two target paths that differ only in case.
const FOLDS_CASE: bool = cfg!(target_os = "macos");

impl LocalOwnerRepository {
    /// Move the checkout to a version of the private or the shared line and write its
    /// files.
    ///
    /// The checkout must have no changed file or executable bit, no pending
    /// addition or removal, and no recorded file whose stored scope differs from
    /// the scope of its version. A pending addition whose file is missing counts as
    /// an addition. A missing recorded file is not an edit, and the move writes it
    /// again when the target has it. No untracked entry may be where the target
    /// puts a file. The one exception is a regular file with the same bytes and
    /// executable bit, which the move adopts. Each refusal comes before any write.
    ///
    /// See the module documentation for the order of the writes and the recovery.
    /// # Arguments
    /// * `checkout` - The admitted checkout.
    /// * `request` - The expected view, the version name, the command and the dry run.
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `tracking` - The path ceilings.
    /// # Returns
    /// The plan and the checkout after the move.
    /// # Errors
    /// Refuses an unfinished earlier update, a changed checkout, an unknown version,
    /// an edit, a pending change of scope, an untracked entry in the way and a
    /// reserved path. A symlink in the
    /// target gives an unsupported refusal, for which the CLI exits 69. A path that
    /// holds bytes of neither state during the writes stops the update, and so do
    /// failed system calls and SQL.
    pub async fn update_checkout(
        &mut self,
        checkout: &str,
        request: UpdateRequest<'_>,
        limits: AdmissionLimits,
        tracking: TrackingLimits,
    ) -> Result<UpdateOutcome, StorageError> {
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
            ensure(&before == request.expected, "update checkout changed")?;
            tx.require_recording_empty_tables().await?;
            tx.require_ready_checkout(checkout).await?;
            let line = Line::read(&mut tx, &self.principal, checkout, limits, &mut work, &mut parse)
                .await?;
            let width = limits.parser.input_bytes;
            // Fossil's update takes "current" as if no version were given.
            let name = match (request.kind, request.version) {
                (MaterializeKind::Update, Some("current")) => None,
                (_, name) => name,
            };
            let (target_index, plain) = match name {
                None if request.kind == MaterializeKind::Open => (line.trunk, false),
                None => line.plain_target(&mut tx, &mut work).await?,
                Some(name) => (line.select(&mut tx, Some(name), limits.parser.input_bytes, &mut work).await?, false),
            };
            let current = line
                .current_pair(&mut tx, &self.principal, limits, &mut work, &mut parse)
                .await?;
            // An update to an S keeps the private files, so it refuses a private file that
            // the S holds here, before any write.
            // A new checkout keeps no private file of the private line.
            let target = if request.kind == MaterializeKind::Open {
                line.own_pair(&mut tx, &self.principal, target_index, limits, &mut work, &mut parse)
                    .await?
            } else {
                line.target_pair(&mut tx, &self.principal, target_index, plain, limits, &mut work, &mut parse)
                    .await?
            };
            // A change of the scope of a recorded file counts as an edit: the move writes
            // the scope of each file from its target, which would lose it.
            let moves = tx
                .validate_recorded_tracking(
                    checkout,
                    (&current.tree, current.part.as_ref()),
                    line.walk.generation,
                    line.walk.pending,
                    limits,
                    &mut work,
                )
                .await?;
            // The summary names the S of a carried pair, which the update reached.
            let from = stamp(&mut tx, current.version(), &mut work).await?;
            let to = stamp(&mut tx, target.version(), &mut work).await?;
            let tree: Vec<String> = target.tree.files.iter().map(|file| file.path.clone()).collect();
            check_target_paths(&target.tree, tracking, FOLDS_CASE)?;
            let rows = tracked_rows(&mut tx, checkout, tracking, &mut work).await?;
            // The racy stamp that the move stores is the second at which it began, before
            // its first read, as a commit stores it. A file that the move writes later has
            // a time no earlier than that second, so the next status or commit reads it.
            let began = super::recording::recording_clock(&mut tx, &mut work).await?;
            let began = began
                .as_real()
                .copied()
                .and_then(super::signature::receipt_second)
                .ok_or(StorageError::state("recording clock invalid"))?;
            // Status's rule finds each edit: the move reads only the files that status
            // reads.
            let largest = tracking
                .retained_bytes
                .min(u64::from(limits.content.max_output_bytes));
            let states = tx
                .classify_tracked(
                    checkout,
                    &before.registered_root,
                    false,
                    largest,
                    tracking,
                    &mut work,
                )
                .await?
                .openable()?;
            let root = tx
                .open_tracking_root(checkout, &before.registered_root, &mut work)
                .await?;
            let protected = tx.tracking_protected_paths()?;
            let protected: Vec<&std::path::Path> = protected.iter().map(|p| p.as_path()).collect();
            let guard = tx.tracking_guard(&root)?;
            let pass = capture::Pass::guarded(&root, &protected, &guard)?;
            // A plain commit records a change of scope on a private branch.
            let way_out = if tx.names_w(&current.tree.hash, &line.walk.branch, &mut work).await? {
                BRANCH_MOVES
            } else {
                MOVES
            };
            let plan = build_plan(&pass, &current.tree, &target.tree, (&states, &moves, way_out), tracking)?;
            // When the repository is inside the checkout, a file that the move writes
            // must not take the name of the database or of a sidecar. The writer
            // refuses such a name too, but only after the plan, and a refusal there
            // would block the update.
            for step in &plan.steps {
                if matches!(step.after, State::Regular(..)) && pass.protects_path(&step.path)? {
                    return Err(StorageError::state(format!(
                        "the version holds {:?}, which is a reserved name of the repository database; nothing was changed",
                        step.path
                    )));
                }
            }
            pass.finish()?;
            let modified = plan
                .changes
                .iter()
                .filter(|change| change.action != FileAction::Unchanged)
                .count();
            // Fossil's checkout refuses an edit, then returns at once at the current
            // version, and writes no missing file.
            let nothing = target.same(&current)
                && (plan.steps.is_empty() || request.kind == MaterializeKind::Checkout);
            if request.dry_run || nothing {
                return Ok(Planned::Done(UpdateOutcome {
                    from,
                    to,
                    changes: plan.changes,
                    modified,
                    tree,
                    wrote: false,
                    undo: UndoNote::None,
                    view: before,
                }));
            }
            let generation = i64::try_from(before.generation).map_err(because("update generation"))?;
            let pending =
                i64::try_from(before.pending_version).map_err(because("update pending version"))?;
            let operation = format!("update:{}:{}", generation + 1, to.hash);
            // Update saves the state of each path that it changes, before it changes the
            // tracked rows, so that undo can bring it back. Checkout clears the saved
            // state, as Fossil's undo_reset does.
            let undo = match request.kind {
                MaterializeKind::Update => {
                    let saves: Vec<(&str, &State, &State)> = plan
                        .steps
                        .iter()
                        .map(|step| (step.path.as_str(), &step.before, &step.after))
                        .collect();
                    tx.save_update_undo(
                        &self.principal,
                        checkout,
                        current.saved(),
                        request.command,
                        &saves,
                        limits.content.max_stored_bytes,
                        &mut work,
                    )
                    .await?
                }
                MaterializeKind::Checkout | MaterializeKind::Open => {
                    tx.reset_undo(checkout, &mut work).await?;
                    UndoNote::None
                }
            };
            write_plan(
                &mut tx,
                checkout,
                &before,
                &current.tree,
                (&target.tree, target.part.as_ref()),
                &rows,
                &plan.steps,
                &operation,
                generation,
                pending,
                width,
                &mut work,
            )
            .await?;
            tx.forget_racy_times(checkout, &mut work).await?;
            tx.store_racy_stamp(checkout, began, &mut work).await?;
            tx.validate_recorded_tracking(
                checkout,
                (&target.tree, target.part.as_ref()),
                generation + 1,
                next_pending(generation, pending),
                limits,
                &mut work,
            )
            .await?;
            tx.check_recording_state(&self.principal, limits, &mut work)
                .await?;
            Ok(Planned::Journal(
                UpdateOutcome {
                    from,
                    to,
                    changes: plan.changes,
                    modified,
                    tree,
                    wrote: true,
                    undo,
                    view: before,
                },
                plan.hints,
            ))
        }
        .await;
        let result = tx.record(result);
        tx.commit().await?;
        let (mut outcome, hints) = match result? {
            Planned::Done(outcome) => return Ok(outcome),
            Planned::Journal(outcome, hints) => (outcome, hints),
        };
        *request
            .planned
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(outcome.to.hash.clone());
        write::hook("planned", "")?;
        self.finish_journal(checkout, Some(&hints), limits, tracking)
            .await?;
        outcome.view = self.read_view(checkout, limits).await?;
        Ok(outcome)
    }

    /// Finish an update that a crash or a conflict interrupted.
    ///
    /// Each write command of the CLI runs it first. It runs the writes of the journal
    /// again, as the module documentation says. A checkout with no journal is left
    /// as it is.
    /// # Arguments
    /// * `checkout` - The admitted checkout.
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `tracking` - The path ceilings.
    /// # Returns
    /// Whether the call finished an update.
    /// # Errors
    /// Refuses a path that holds bytes of neither state, and failed system calls and
    /// SQL. The checkout then stays `recovering` or `blocked`.
    pub async fn finish_update(
        &mut self,
        checkout: &str,
        limits: AdmissionLimits,
        tracking: TrackingLimits,
    ) -> Result<bool, StorageError> {
        self.finish_journal(checkout, None, limits, tracking).await
    }

    /// Say whether the checkout holds the journal of an unfinished update.
    /// # Arguments
    /// * `checkout` - The admitted checkout.
    /// # Returns
    /// `None` for a ready checkout, or the state of the journal, `pending` or `blocked`.
    /// # Errors
    /// Refuses SQL failures.
    pub async fn unfinished_update(
        &mut self,
        checkout: &str,
    ) -> Result<Option<String>, StorageError> {
        let mut tx = self.store.begin_read().await?;
        let rows = tx
            .query_bound(
                "SELECT state FROM g_journal WHERE checkout_id=?1",
                vec![Value::Text(checkout.into())],
            )
            .await;
        let rows = tx.record(rows);
        tx.commit().await?;
        let rows = rows?;
        let Some(row) = at_most_one(&rows, JOURNAL)? else {
            return Ok(None);
        };
        let [state] = columns(row, JOURNAL)?;
        Ok(Some(text_value(state, JOURNAL)?))
    }

    /// Tell whether stock Fossil added artifacts since the last write of Gossil.
    ///
    /// The next write admits them with the full proof, as `verify` does, or refuses
    /// them. A read only says so, and reads on.
    /// # Returns
    /// True when a blob or a receive record of stock Fossil lies above the mark of
    /// `g_admitted`.
    /// # Errors
    /// Refuses SQL failures.
    pub async fn unadmitted_arrivals(&mut self) -> Result<bool, StorageError> {
        let mut tx = self.store.begin_read().await?;
        let rows = tx
            .query_bound(super::recording_admission::ARRIVED, vec![])
            .await;
        let rows = tx.record(rows);
        tx.commit().await?;
        Ok(rows? != vec![vec![Value::Integer(0)]])
    }

    /// Read the view of the checkout in its own transaction.
    /// # Arguments
    /// * `checkout` - The checkout.
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// The view.
    /// # Errors
    /// Refuses SQL failures.
    pub(super) async fn read_view(
        &mut self,
        checkout: &str,
        limits: AdmissionLimits,
    ) -> Result<CheckoutView, StorageError> {
        let (_, mut work, _) = super::verification::proof_ledgers(limits)?;
        let mut tx = self.store.begin_read().await?;
        let result = tx
            .read_checkout_view_budgeted(&self.principal, checkout, &mut work)
            .await;
        let result = tx.record(result);
        tx.commit().await?;
        result
    }

    /// Run the writes of the journal, and finish or block it.
    /// # Arguments
    /// * `checkout` - The checkout.
    /// * `hints` - The facts of each untracked file that the plan adopted, when the plan ran in
    ///   this process.
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `tracking` - The path ceilings.
    /// # Returns
    /// Whether a journal was finished.
    /// # Errors
    /// As for [`Self::finish_update`].
    pub(super) async fn finish_journal(
        &mut self,
        checkout: &str,
        hints: Option<&Hints>,
        limits: AdmissionLimits,
        tracking: TrackingLimits,
    ) -> Result<bool, StorageError> {
        let (content, mut work, _) = super::verification::proof_ledgers(limits)?;
        let limits = AdmissionLimits {
            content,
            parser: limits.parser,
        };
        let empty = Hints::new();
        let hints = hints.unwrap_or(&empty);
        let mut tx = self.store.begin_write().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut work).await?;
            tx.require_native_checkout().await?;
            tx.check_recording_state(&self.principal, limits, &mut work).await?;
            let width = limits.parser.input_bytes;
            let journal = bounded_rows(&mut tx, "SELECT operation_id FROM g_journal WHERE checkout_id=?1", vec![Value::Text(checkout.into())], 1, width, &mut work).await?;
            let Some(row) = at_most_one(&journal, JOURNAL)? else {
                return Ok(None);
            };
            let [operation] = columns(row, JOURNAL)?;
            let operation = text_value(operation, JOURNAL)?;
            let rows = bounded_rows(&mut tx, "SELECT CAST(path AS BLOB),before_kind,before_hash,before_mode,after_kind,after_hash,after_mode FROM g_journal_file WHERE checkout_id=?1 ORDER BY path", vec![Value::Text(checkout.into())], tracking.paths.saturating_mul(2).max(1), tracking.path_bytes.saturating_add(512), &mut work).await?;
            let mut steps = Vec::new();
            for row in &rows {
                let [path, bk, bh, bm, ak, ah, am] = columns(row, JOURNAL_ROW)?;
                let path = text_value(path, JOURNAL_ROW)?;
                capture::checked_path(&path, tracking)?;
                steps.push(Step { path, before: State::read(bk, bh, bm)?, after: State::read(ak, ah, am)? });
            }
            let view = tx.read_checkout_view_budgeted(&self.principal, checkout, &mut work).await?;
            let root = tx.open_tracking_root(checkout, &view.registered_root, &mut work).await?;
            let protected = tx.tracking_protected_paths()?;
            let protected: Vec<&std::path::Path> = protected.iter().map(|p| p.as_path()).collect();
            let guard = tx.tracking_guard(&root)?;
            let pass = capture::Pass::guarded(&root, &protected, &guard)?;
            let written = match run_steps(&mut tx, &self.principal, checkout, &pass, &operation, &steps, hints, &mut work).await? {
                Ok(written) => written,
                Err((path, reason)) => {
                    pass.finish()?;
                    block(&mut tx, checkout, &path).await?;
                    return Ok(Some(Err(format!(
                        "the update stopped at {path:?}: {reason}. Nothing at that path was changed. \
                         Move that entry aside, or put the file back as it was, then run any write command, such as gos v update, to finish the update."
                    ))));
                }
            };
            // Store the time of each file that the journal wrote and that equals its
            // record, so that the next status or commit can trust it. A file that differs
            // from its record, as after `revert -r` or an undo of a revert, gets the time
            // 0, so that each later status reads it and finds the edit.
            let after: BTreeMap<&str, (&String, &i64)> = steps
                .iter()
                .filter_map(|step| match &step.after {
                    State::Regular(hash, mode) => Some((step.path.as_str(), (hash, mode))),
                    State::Absent | State::Directory => None,
                })
                .collect();
            let times = written
                .iter()
                .filter_map(|(path, seen)| after.get(path.as_str()).map(|(hash, mode)| (path, seen, *hash, *mode)));
            for (path, seen, hash, mode) in times {
                let [inode, ctime] = super::signature::Identity::values(seen.identity());
                tx.recording_execute("UPDATE g_vfile SET (mtime,inode,ctime)=(SELECT CASE WHEN m THEN ?1 ELSE 0 END,CASE WHEN m THEN ?6 END,CASE WHEN m THEN ?7 END FROM (SELECT isexe=?4 AND (SELECT uuid FROM blob WHERE rid=g_vfile.rid)=?5 AS m)) WHERE checkout_id=?2 AND pathname=?3 AND deleted=0", vec![Value::Integer(seen.mtime()), Value::Text(checkout.into()), Value::Text(path.clone()), Value::Integer(*mode), Value::Text(hash.clone()), inode, ctime], &mut work).await?;
            }
            // When an undo or a redo writes bytes that the repository lacks, the plan
            // left them in the saved row, and the row takes the replaced bytes only now.
            if operation.starts_with("undo:") || operation.starts_with("redo:") {
                tx.finish_swap(&self.principal, checkout, &steps, &mut work)
                    .await?;
            }
            pass.finish()?;
            write::hook("finish", "")?;
            for sql in ["DELETE FROM g_journal_file WHERE checkout_id=?1", "DELETE FROM g_journal WHERE checkout_id=?1", "UPDATE g_checkout SET availability='ready' WHERE checkout_id=?1"] {
                tx.recording_execute(sql, vec![Value::Text(checkout.into())], &mut work).await?;
            }
            tx.check_recording_state(&self.principal, limits, &mut work).await?;
            Ok(Some(Ok(())))
        }
        .await;
        let result = tx.record(result);
        tx.commit().await?;
        match result? {
            None => Ok(false),
            Some(Ok(())) => Ok(true),
            Some(Err(message)) => Err(StorageError::state(message)),
        }
    }
}

/// The result of the plan transaction.
enum Planned {
    /// Nothing to write: a dry run, or nothing to do.
    Done(UpdateOutcome),
    /// A journal to run, and the facts of each untracked file that the plan adopted.
    Journal(UpdateOutcome, Hints),
}

/// One tracked row of the checkout.
struct Tracked {
    /// The recorded time.
    mtime: i64,
    /// The recorded inode and change time.
    identity: Option<super::signature::Identity>,
}

/// Read the tracked rows of the checkout by path.
/// # Arguments
/// * `tx` - The transaction.
/// * `checkout` - The checkout.
/// * `tracking` - The path ceilings.
/// * `work` - The operation ledger.
/// # Returns
/// The rows by path.
/// # Errors
/// Refuses malformed rows and SQL failures.
async fn tracked_rows(
    tx: &mut WriteTransaction<'_>,
    checkout: &str,
    tracking: TrackingLimits,
    work: &mut Budget,
) -> Result<BTreeMap<String, Tracked>, StorageError> {
    let rows = bounded_rows(
        tx,
        "SELECT CAST(pathname AS BLOB),mtime,inode,ctime FROM g_vfile WHERE checkout_id=?1 ORDER BY pathname",
        vec![Value::Text(checkout.into())],
        tracking.paths,
        tracking.path_bytes.saturating_add(128),
        work,
    )
    .await?;
    let mut tracked = BTreeMap::new();
    for row in rows {
        const SHAPE: &str = "update tracked shape";
        let [path, mtime, inode, ctime] = columns(&row, SHAPE)?;
        let path = text_value(path, SHAPE)?;
        capture::checked_path(&path, tracking)?;
        tracked.insert(
            path,
            Tracked {
                mtime: integer_value(mtime, SHAPE)?,
                identity: super::signature::Identity::read(inode, ctime)?,
            },
        );
    }
    Ok(tracked)
}

/// The two lines of check-ins of a checkout, as the transaction of a plan reads them.
pub(super) struct Line {
    /// The walk of the history, with the shared root, the tips and the counters.
    pub(super) walk: super::recorded_history::Walk,
    /// Each version: the private line newest first, then the shared line newest
    /// first, then the shared root.
    pub(super) versions: Vec<LineVersion>,
    /// The index of the version that the checkout is at: its combined head, or its
    /// shared head when it has none.
    pub(super) current: usize,
    /// The index of the version that `current`, `prev` and `next` start from: the
    /// shared head in a carried pair, and otherwise `current`.
    pub(super) cursor: usize,
    /// The count of check-ins of the private line, which come first.
    pub(super) private: usize,
    /// The index of the shared root, which follows the shared line `trunk`.
    pub(super) root: usize,
    /// The index of the tip of the shared line, which the name `trunk` selects, or of
    /// the root when the shared line has no check-in.
    pub(super) trunk: usize,
}

impl Line {
    /// Walk the history and read both lines of the checkout.
    /// # Arguments
    /// * `tx` - The plan transaction.
    /// * `principal` - The owner.
    /// * `checkout` - The checkout whose version the lines hold.
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// The lines, with the current version found on them.
    /// # Errors
    /// Refuses a current version that is not on a line, and the refusals of the walk.
    pub(super) async fn read(
        tx: &mut WriteTransaction<'_>,
        principal: &crate::storage::policy::Principal,
        checkout: &str,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut super::ParseWork,
    ) -> Result<Self, StorageError> {
        let root = tx.public_root().await?;
        let walk = tx
            .walk_recorded_history(
                principal,
                &root,
                limits,
                work,
                parse,
                Reach::Parent,
                Some(checkout),
            )
            .await?;
        let width = limits.parser.input_bytes;
        let mut budget = walk.bound;
        let (private, included) = chain(
            tx,
            &walk.shared,
            walk.tip(true),
            true,
            &mut budget,
            width,
            work,
        )
        .await?;
        let (shared, _) = chain(
            tx,
            &walk.shared,
            walk.tip(false),
            false,
            &mut budget,
            width,
            work,
        )
        .await?;
        let mut versions = join_lines(&private, &shared, &walk.shared);
        // The first L follows its included S, which may be an S of any shared branch.
        let mut starts = Vec::new();
        if let Some(included) = included {
            starts.push((private.len() - 1, included));
        }
        // Each private and shared branch follows, from its leaf back to its first
        // check-in. The first one follows an S, an L or a W of another branch, which
        // `prev` selects.
        for tip in &walk.branch_tips {
            let (chain, left) = branch_chain(tx, tip.rid, &mut budget, width, work).await?;
            let first = versions.len();
            let count = chain.len();
            for (index, (rid, hash)) in chain.into_iter().enumerate() {
                versions.push(LineVersion {
                    rid,
                    hash,
                    prev: (index + 1 < count).then(|| first + index + 1),
                    next: index.checked_sub(1).map(|newer| first + newer),
                    branch_tip: Some(first),
                });
            }
            starts.push((first + count - 1, left));
        }
        for (start, left) in starts {
            let parent = versions.iter().position(|version| version.hash == left);
            // A read leaves out a public check-in of stock Fossil on a name of a private
            // line, which `verify` and each write refuse, so a stock branch that grows
            // from it starts with no parent in a read.
            if parent.is_none() && tx.lenient {
                continue;
            }
            versions[start].prev =
                Some(parent.ok_or(StorageError::state("update private branch parent"))?);
        }
        // After a merge of stock Fossil from its own leaf, the S that the checkout is at,
        // or that the private tip includes, can be the side of the merge, on no line.
        // It joins the versions with its first parent, so that plain `update` moves on
        // to the leaf of `trunk`, which follows it.
        let mut side = vec![walk.shared_head.clone()];
        if let Some(tip) = private.first() {
            let rows = bounded_rows(
                tx,
                "SELECT CAST(b.uuid AS BLOB) FROM blob b WHERE b.rid=(SELECT pid FROM plink WHERE cid=?1 ORDER BY isprim LIMIT 1)",
                vec![Value::Integer(tip.0)],
                1,
                width,
                work,
            )
            .await?;
            side.push(one_text(&rows, "update private line parent")?);
        }
        for hash in side {
            if versions.iter().any(|version| version.hash == hash) {
                continue;
            }
            let rows = bounded_rows(
                tx,
                "SELECT b.rid,(SELECT CAST(c.uuid AS BLOB) FROM plink p JOIN blob c ON c.rid=p.pid WHERE p.cid=b.rid AND p.isprim=1) FROM blob b WHERE b.uuid=?1 AND NOT EXISTS(SELECT 1 FROM private v WHERE v.rid=b.rid)",
                vec![Value::Text(hash.clone())],
                1,
                width,
                work,
            )
            .await?;
            // The query gives two columns.
            let row = exactly_one(&rows, "update side version")?;
            let (rid, parent) = (&row[0], &row[1]);
            let parent = text_value(parent, "update side version")?;
            let prev = versions.iter().position(|version| version.hash == parent);
            versions.push(LineVersion {
                rid: integer_value(rid, "update side version")?,
                hash,
                prev,
                next: None,
                branch_tip: None,
            });
        }
        let current_hash = walk
            .current
            .clone()
            .unwrap_or_else(|| walk.shared.hash.clone());
        let find = |hash: &str| {
            versions
                .iter()
                .position(|version| version.hash == hash)
                .ok_or(StorageError::state(
                    "recording checkout version is not on the private line",
                ))
        };
        let current = find(&current_hash)?;
        // In a carried pair the combined head, an L, does not include the shared head.
        let cursor = if current < private.len() {
            let rows = bounded_rows(
                tx,
                "SELECT CAST(b.uuid AS BLOB) FROM blob b WHERE b.rid=(SELECT pid FROM plink WHERE cid=?1 ORDER BY isprim LIMIT 1)",
                vec![Value::Integer(versions[current].rid)],
                1,
                width,
                work,
            )
            .await?;
            let included = one_text(&rows, "update private line parent")?;
            if included == walk.shared_head {
                current
            } else {
                find(&walk.shared_head)?
            }
        } else {
            current
        };
        let trunk = private.len();
        Ok(Self {
            walk,
            versions,
            current,
            cursor,
            private: private.len(),
            root: private.len() + shared.len(),
            trunk,
        })
    }

    /// Pick the version that a name selects on the lines.
    ///
    /// A keyword or a hash selects as [`select`] does. A branch or tag name selects the
    /// newest check-in with that name, through [`version_name::newest_with_name`].
    /// # Arguments
    /// * `tx` - The transaction of the command.
    /// * `name` - The name, or `None` for the tip.
    /// * `width` - The ceiling of one value.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The index of the selected version.
    /// # Errors
    /// The refusals of [`select`] and of [`version_name::newest_with_name`], and a name
    /// whose check-in is not on the lines of the checkout.
    pub(super) async fn select(
        &self,
        tx: &mut WriteTransaction<'_>,
        name: Option<&str>,
        width: usize,
        work: &mut Budget,
    ) -> Result<usize, StorageError> {
        match select(name, &self.versions, self.cursor, self.trunk)? {
            Selected::Index(index) => Ok(index),
            Selected::Symbol { name, scope } => {
                let hash = version_name::newest_with_name(tx, name, scope, width, work)
                    .await?
                    .ok_or_else(|| version_name::unknown_name(name, scope))?;
                position(&self.versions, name, &hash)
            }
            Selected::Unmatched { name, error } => {
                match version_name::newest_with_name(tx, name, NameScope::Either, width, work)
                    .await?
                {
                    Some(hash) => position(&self.versions, name, &hash),
                    // A name that starts like a date and is no tag is a date.
                    None if error.is_empty() => Err(version_name::dated(name)),
                    None => Err(StorageError::state(error)),
                }
            }
        }
    }

    /// Read the files of a version of the lines.
    /// # Arguments
    /// * `tx` - The plan transaction.
    /// * `principal` - The owner.
    /// * `index` - The index of the version.
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// The version, with its files.
    /// # Errors
    /// Refuses a version that does not parse, and SQL failures.
    pub(super) async fn version(
        &self,
        tx: &mut WriteTransaction<'_>,
        principal: &crate::storage::policy::Principal,
        index: usize,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut super::ParseWork,
    ) -> Result<RecordedCommit, StorageError> {
        let hash = &self.versions[index].hash;
        if *hash == self.walk.shared.hash {
            return Ok(self.walk.shared.clone());
        }
        if let Some(tip) = self
            .walk
            .commits
            .iter()
            .find(|walked| walked.commit.hash == *hash)
        {
            return Ok(tip.commit.clone());
        }
        tx.recorded_version(principal, hash, limits, work, parse)
            .await
    }

    /// Read the included S of a version: the shared part of a private check-in.
    /// # Arguments
    /// * `tx` - The plan transaction.
    /// * `principal` - The owner.
    /// * `version` - The version.
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// The included S of a private check-in, or `None` for a public version.
    /// # Errors
    /// The refusals of [`WriteTransaction::included_shared`].
    pub(super) async fn shared_part(
        &self,
        tx: &mut WriteTransaction<'_>,
        principal: &crate::storage::policy::Principal,
        version: &RecordedCommit,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut super::ParseWork,
    ) -> Result<Option<RecordedCommit>, StorageError> {
        let Some(hash) = version.last_parent() else {
            return Ok(None);
        };
        // An S of a shared branch other than `trunk` may follow the tip of the shared
        // line, and it is public, so it has no included S.
        if version.hash == self.walk.shared.hash
            || !tx.artifact_is_private(&version.hash, work).await?
        {
            return Ok(None);
        }
        // A private check-in that names the tip of the shared line includes it.
        if let Some(tip) = self.walk.tip(false).filter(|tip| tip.hash == hash) {
            return Ok(Some(tip.clone()));
        }
        tx.included_shared(principal, version, &self.walk.shared, limits, work, parse)
            .await
    }
}

impl Line {
    /// Give the tree of the checkout, at its pair.
    /// # Arguments
    /// * `tx` - The plan transaction.
    /// * `principal` - The owner.
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// The tree of the combined head beside the shared head.
    /// # Errors
    /// The refusals of [`WriteTransaction::checkout_tree`].
    pub(super) async fn current_pair(
        &self,
        tx: &mut WriteTransaction<'_>,
        principal: &crate::storage::policy::Principal,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut super::ParseWork,
    ) -> Result<CheckoutTree, StorageError> {
        let version = self
            .version(tx, principal, self.current, limits, work, parse)
            .await?;
        tx.checkout_tree(
            principal,
            &self.walk.shared,
            &version,
            &self.walk.shared_head,
            limits,
            work,
            parse,
        )
        .await
    }

    /// Give the files of a version that a name selects, for `cat` and `diff`.
    ///
    /// No name, or `current`, gives the tree of the checkout, which in a carried pair
    /// holds the private files of L beside the files of S. Each other name gives its
    /// version.
    /// # Arguments
    /// * `tx` - The transaction.
    /// * `principal` - The owner.
    /// * `name` - The name, or `None` for the checkout.
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// The version, with its files.
    /// # Errors
    /// The refusals of [`Line::select`] and of the reads.
    pub(super) async fn named_tree(
        &self,
        tx: &mut WriteTransaction<'_>,
        principal: &crate::storage::policy::Principal,
        name: Option<&str>,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut super::ParseWork,
    ) -> Result<RecordedCommit, StorageError> {
        match name {
            None | Some("current") => Ok(self
                .current_pair(tx, principal, limits, work, parse)
                .await?
                .tree),
            Some(name) => {
                let index = self
                    .select(tx, Some(name), limits.parser.input_bytes, work)
                    .await?;
                self.version(tx, principal, index, limits, work, parse)
                    .await
            }
        }
    }

    /// Give the tree of the pair that a version gives alone: a private check-in beside
    /// its included S, and a public version with no combined head.
    /// # Arguments
    /// * `tx` - The plan transaction.
    /// * `principal` - The owner.
    /// * `index` - The index of the version.
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// The tree.
    /// # Errors
    /// The refusals of the reads.
    pub(super) async fn own_pair(
        &self,
        tx: &mut WriteTransaction<'_>,
        principal: &crate::storage::policy::Principal,
        index: usize,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut super::ParseWork,
    ) -> Result<CheckoutTree, StorageError> {
        let version = self
            .version(tx, principal, index, limits, work, parse)
            .await?;
        let part = self
            .shared_part(tx, principal, &version, limits, work, parse)
            .await?;
        Ok(CheckoutTree {
            tree: version,
            part,
            carried: false,
        })
    }

    /// Give the tree of the pair that an update to a version reaches.
    ///
    /// An update to an S keeps the private files. The pair is the S beside the
    /// combined head when it is an L, and otherwise beside the tip of the private
    /// line. Plain `update` keeps the tip of the private line. With no private line,
    /// the pair is the S alone. An update to an L or a W gives the pair of that version.
    /// # Arguments
    /// * `tx` - The plan transaction.
    /// * `principal` - The owner.
    /// * `index` - The index of the selected version.
    /// * `plain` - True for plain `update`, which keeps the tip of the private line.
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// The tree of the pair.
    /// # Errors
    /// Refuses a private file that the S holds, and the refusals of the reads.
    #[allow(
        clippy::too_many_arguments,
        reason = "one target takes the version, the kind of update and the ledgers"
    )]
    pub(super) async fn target_pair(
        &self,
        tx: &mut WriteTransaction<'_>,
        principal: &crate::storage::policy::Principal,
        index: usize,
        plain: bool,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut super::ParseWork,
    ) -> Result<CheckoutTree, StorageError> {
        let version = self
            .version(tx, principal, index, limits, work, parse)
            .await?;
        let public = version.hash == self.walk.shared.hash
            || !tx.artifact_is_private(&version.hash, work).await?;
        // The private check-in whose private files stay: the combined head when it is
        // an L, and otherwise the tip of the private line, when there is one.
        let keep = match (public, self.private) {
            (false, _) | (true, 0) => None,
            (true, _) if !plain && self.current < self.private => Some(self.current),
            (true, _) => Some(0),
        };
        let Some(keep) = keep else {
            return self
                .own_pair(tx, principal, index, limits, work, parse)
                .await;
        };
        let private = self
            .version(tx, principal, keep, limits, work, parse)
            .await?;
        // Refuse a private file that the S holds as a file or as a directory, before any
        // write. A private commit records the removal of such a file only at the tip of
        // the private line, so the way out starts there.
        if let Some(included) = self
            .shared_part(tx, principal, &private, limits, work, parse)
            .await?
            && included.hash != version.hash
        {
            let held = collisions(&private, &included, &version);
            if !held.is_empty() {
                let at_tip = keep == 0 && self.current == 0;
                return Err(StorageError::state(held_shared(
                    &version.hash,
                    &held,
                    at_tip,
                )));
            }
        }
        tx.checkout_tree(
            principal,
            &self.walk.shared,
            &private,
            &version.hash,
            limits,
            work,
            parse,
        )
        .await
    }

    /// Pick the version of plain `update`, which never changes the branch of the
    /// checkout.
    ///
    /// On a private branch it is the leaf of that branch. On a shared branch it is the
    /// tip of the private line when its included S is the leaf of that branch.
    /// Otherwise it is the leaf of the branch, beside the tip of the private line. So the
    /// update never moves the shared files back to an older S.
    /// # Arguments
    /// * `tx` - The plan transaction.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The index of the version, and whether it is an S that keeps the tip of the
    /// private line.
    /// # Errors
    /// Refuses SQL failures.
    pub(super) async fn plain_target(
        &self,
        tx: &mut WriteTransaction<'_>,
        work: &mut Budget,
    ) -> Result<(usize, bool), StorageError> {
        let at = &self.versions[self.current];
        if let Some(tip) = at.branch_tip
            && self.current == self.cursor
            && tx.artifact_is_private(&at.hash, work).await?
        {
            return Ok((tip, false));
        }
        // The shared head: the cursor, or the included S of the private check-in that
        // the cursor names. Its branch is the branch of the checkout.
        let shared = if self.cursor < self.private {
            self.versions
                .iter()
                .position(|version| version.hash == self.walk.shared_head)
                .ok_or(StorageError::state("update private line parent"))?
        } else {
            self.cursor
        };
        // The leaf of the shared branch of the checkout, and the versions of that branch.
        let on_trunk = |index: usize| (self.private..=self.root).contains(&index);
        let leaf = if on_trunk(shared) {
            self.trunk
        } else {
            self.versions[shared].branch_tip.unwrap_or(self.trunk)
        };
        if self.private == 0 {
            return Ok((leaf, false));
        }
        let rows = bounded_rows(
            tx,
            "SELECT CAST(b.uuid AS BLOB) FROM blob b WHERE b.rid=(SELECT pid FROM plink WHERE cid=?1 ORDER BY isprim LIMIT 1)",
            vec![Value::Integer(self.versions[0].rid)],
            1,
            self.walk.shared.hash.len().saturating_add(64),
            work,
        )
        .await?;
        let included = one_text(&rows, "update private line parent")?;
        let included = self
            .versions
            .iter()
            .position(|version| version.hash == included)
            .ok_or(StorageError::state("update private line parent"))?;
        // Plain `update` never moves the shared files back. So it goes to the tip of the
        // private line only when that tip includes the leaf of the branch. When the tip
        // includes an older S of the branch, or an S of another branch, the update stays
        // at the leaf and keeps the private files of the tip, as a carried pair (answer
        // 3 of the decisions on the private files after an update).
        Ok(if included == leaf {
            (0, false)
        } else {
            (leaf, true)
        })
    }
}

/// Give the heads of the checkout at a version: the shared head and the combined head.
///
/// A private check-in stands beside its included S, which is the shared head. A public
/// version, the root or a check-in of the shared line, is the shared head, with no
/// combined head.
/// # Arguments
/// * `version` - The version.
/// * `shared_part` - Its included S, for a private check-in.
/// # Returns
/// The shared head and the combined head.
pub(super) fn checkout_pair<'a>(
    version: &'a RecordedCommit,
    shared_part: Option<&'a RecordedCommit>,
) -> (&'a str, Option<&'a str>) {
    match shared_part {
        Some(shared) => (&shared.hash, Some(&version.hash)),
        None => (&version.hash, None),
    }
}

/// The tree of a checkout: its version, the included S of that version, and whether
/// the pair is carried.
pub(super) struct CheckoutTree {
    /// The version, or for a carried pair a version with the hash of L and the files
    /// of [`carry`].
    pub(super) tree: RecordedCommit,
    /// The shared head: the included S of a private version, or `None` for a public
    /// version.
    pub(super) part: Option<RecordedCommit>,
    /// True for a carried pair, whose S is not the included S of its L.
    pub(super) carried: bool,
}

impl CheckoutTree {
    /// Give the version that the pair is at, as a summary names it: the S of a carried
    /// pair, and otherwise the version.
    /// # Returns
    /// The version.
    pub(super) fn version(&self) -> &RecordedCommit {
        match &self.part {
            Some(shared) if self.carried => shared,
            _ => &self.tree,
        }
    }

    /// Say whether two trees are the same pair.
    /// # Arguments
    /// * `other` - The other tree.
    /// # Returns
    /// True when both heads are the same.
    pub(super) fn same(&self, other: &CheckoutTree) -> bool {
        let heads = |tree: &CheckoutTree| {
            (
                tree.tree.hash.clone(),
                tree.part.as_ref().map(|part| part.hash.clone()),
            )
        };
        heads(self) == heads(other)
    }

    /// Give what the saved state of undo names: the RID of the version, and the S of a
    /// carried pair.
    /// # Returns
    /// The RID and the hash of the S, which is `None` unless the pair is carried.
    pub(super) fn saved(&self) -> (i64, Option<&str>) {
        let shared = self
            .part
            .as_ref()
            .filter(|_| self.carried)
            .map(|part| part.hash.as_str());
        (self.tree.rid, shared)
    }
}

/// Give the tree of a carried pair (S, L), which holds each file of S and each private file of L.
///
/// A private file of L is a file of L that its included S does not hold. A path has one
/// scope, so S may hold no private file of L, nor a file under it or above it.
/// # Arguments
/// * `private` - The check-in L.
/// * `included` - The included S of L.
/// * `shared` - The S of the pair.
/// # Returns
/// A version with the identity of L and the files of the pair, in path order.
/// # Errors
/// Refuses a private file of L whose path S holds, as a file or as a directory, and
/// names each one.
pub(super) fn carry(
    private: &RecordedCommit,
    included: &RecordedCommit,
    shared: &RecordedCommit,
) -> Result<RecordedCommit, StorageError> {
    let held = collisions(private, included, shared);
    if !held.is_empty() {
        return Err(StorageError::state(held_shared(&shared.hash, &held, true)));
    }
    let own: Vec<&RecordedFile> = private
        .files
        .iter()
        .filter(|file| !holds(included, &file.path))
        .collect();
    let mut files: Vec<RecordedFile> = shared.files.clone();
    files.extend(own.into_iter().cloned());
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(RecordedCommit {
        files,
        ..private.clone()
    })
}

/// Say whether a tree holds a file at a path.
/// # Arguments
/// * `tree` - The tree, in path order.
/// * `path` - The path.
/// # Returns
/// True when the tree holds a file there.
fn holds(tree: &RecordedCommit, path: &str) -> bool {
    tree.files
        .binary_search_by(|file| file.path.as_str().cmp(path))
        .is_ok()
}

/// Find each private file of L that an S holds, at its path, below it as a directory,
/// or above it as a file in the place of a directory.
/// # Arguments
/// * `private` - The check-in L.
/// * `included` - The included S of L.
/// * `shared` - The S of the pair.
/// # Returns
/// Each collision, as a line that names the private path and, for a directory or a
/// file above it, the shared path.
pub(super) fn collisions(
    private: &RecordedCommit,
    included: &RecordedCommit,
    shared: &RecordedCommit,
) -> Vec<String> {
    let mut held = Vec::new();
    for file in private
        .files
        .iter()
        .filter(|file| !holds(included, &file.path))
    {
        let path = file.path.as_str();
        if holds(shared, path) {
            held.push(path.to_owned());
            continue;
        }
        // A shared file below the private path, which the private file would hide.
        let below = format!("{path}/");
        let start = shared
            .files
            .partition_point(|other| other.path.as_str() < below.as_str());
        if let Some(other) = shared
            .files
            .get(start)
            .filter(|other| other.path.starts_with(&below))
        {
            held.push(format!(
                "{path} (a private file where the shared file {} needs a directory)",
                other.path
            ));
            continue;
        }
        // A shared file at a directory of the private path.
        if let Some(above) = path
            .match_indices('/')
            .map(|(at, _)| &path[..at])
            .find(|above| holds(shared, above))
        {
            held.push(format!(
                "{path} (a private file in the directory {above}, which is a shared file there)"
            ));
        }
    }
    held
}

/// Refuse a pair whose S holds a private file of the checkout.
/// # Arguments
/// * `shared` - The hash of the S.
/// * `paths` - Each private path that the S holds, as [`collisions`] names it.
/// * `at_tip` - True when the checkout is at the tip of the private line, whose private
///   files the pair keeps, so that a private commit there records a removal.
/// # Returns
/// The refusal, which names each path and the way out.
pub(super) fn held_shared(shared: &str, paths: &[String], at_tip: bool) -> String {
    let lines: Vec<String> = paths.iter().map(|path| format!("  {path}")).collect();
    let way = if at_tip {
        "Remove each one from the private line with gos v rm and gos v commit, move the file aside, then run the command again. Or update to a private check-in."
    } else {
        "The private files come from the tip of the private line. Run gos v update tip, remove each one there with gos v rm and gos v commit, move the file aside, then run the command again. Or update to a private check-in."
    };
    format!(
        "the shared version {shared} holds each of these paths as a shared file or directory, and the checkout keeps it as a private file:\n{}\nA path has one scope, so the private files cannot stay beside that version. {way} Nothing was changed.",
        lines.join("\n")
    )
}

impl WriteTransaction<'_> {
    /// Give the tree of the checkout at a version and its shared head.
    ///
    /// A public version is its own tree. A private version stands beside its included
    /// S. When the shared head is another S, the pair is carried. Its tree is the S and
    /// the private files of L, as [`carry`] gives it. A W always stands beside its base S.
    /// # Arguments
    /// * `principal` - The owner.
    /// * `root` - The shared root.
    /// * `version` - The combined head, or the shared head when there is none.
    /// * `shared_head` - The shared head of the checkout.
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// The tree.
    /// # Errors
    /// Refuses a W beside another S, a private file that the S holds, and the refusals
    /// of the reads.
    #[allow(
        clippy::too_many_arguments,
        reason = "one tree takes the pair and the ledgers"
    )]
    pub(super) async fn checkout_tree(
        &mut self,
        principal: &crate::storage::policy::Principal,
        root: &RecordedCommit,
        version: &RecordedCommit,
        shared_head: &str,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut super::ParseWork,
    ) -> Result<CheckoutTree, StorageError> {
        let included = match self
            .included_shared(principal, version, root, limits, work, parse)
            .await?
        {
            Some(included) if included.hash != shared_head => included,
            part => {
                return Ok(CheckoutTree {
                    tree: version.clone(),
                    part,
                    carried: false,
                });
            }
        };
        // Only a check-in of the private line has a carried pair; a W stands beside its
        // base S.
        let branch = self
            .checkin_branch(version.rid, limits.parser.input_bytes, work)
            .await?
            .unwrap_or_default();
        ensure(
            branch.starts_with("gossil-private/"),
            "recording checkout heads differ from the selected version",
        )?;
        let shared = if shared_head == root.hash {
            root.clone()
        } else {
            self.recorded_version(principal, shared_head, limits, work, parse)
                .await?
        };
        Ok(CheckoutTree {
            tree: carry(version, &included, &shared)?,
            part: Some(shared),
            carried: true,
        })
    }
}

/// Join the two lines and the root into one list of versions, with the first parent
/// and the next version of each.
///
/// The first private check-in has no previous version here. Its included S may be an S
/// of any shared branch, which [`Line::read`] finds once it has read the branches.
/// # Arguments
/// * `private` - The private line, newest first.
/// * `shared` - The shared line, newest first.
/// * `root` - The shared root.
/// # Returns
/// The private line, the shared line and the root.
fn join_lines(
    private: &[(i64, String)],
    shared: &[(i64, String)],
    root: &RecordedCommit,
) -> Vec<LineVersion> {
    let (p, s) = (private.len(), shared.len());
    let root_index = p + s;
    let first_shared = (s > 0).then(|| p + s - 1);
    let mut versions = Vec::with_capacity(root_index + 1);
    for (index, (rid, hash)) in private.iter().enumerate() {
        versions.push(LineVersion {
            rid: *rid,
            hash: hash.clone(),
            prev: (index + 1 < p).then_some(index + 1),
            next: index.checked_sub(1),
            branch_tip: None,
        });
    }
    for (index, (rid, hash)) in shared.iter().enumerate() {
        versions.push(LineVersion {
            rid: *rid,
            hash: hash.clone(),
            prev: Some(p + index + 1),
            next: (index > 0).then(|| p + index - 1),
            branch_tip: None,
        });
    }
    // The next version of the root is the first check-in of the shared line, or the
    // first private check-in when the shared line has none.
    versions.push(LineVersion {
        rid: root.rid,
        hash: root.hash.clone(),
        prev: None,
        next: first_shared.or_else(|| p.checked_sub(1)),
        branch_tip: None,
    });
    versions
}

/// Read one line from its tip back through the first parent of each check-in, until
/// it leaves the line: at the root for the shared line, and at the included S of the
/// first private check-in for the private line.
/// # Arguments
/// * `tx` - The transaction.
/// * `root` - The shared root.
/// * `tip` - The tip, or `None` before the first check-in of the line.
/// * `private` - True for the private line.
/// * `budget` - The count of check-ins that both lines may still hold, from the
///   generation.
/// * `width` - The ceiling of one value.
/// * `work` - The operation ledger.
/// # Returns
/// The RID and hash of each check-in, newest first, and the hash of the version where
/// the line left, for the private line.
/// # Errors
/// Refuses a line longer than the generation allows, and SQL failures.
#[allow(
    clippy::type_complexity,
    reason = "the line and the version where it leaves come together"
)]
async fn chain(
    tx: &mut WriteTransaction<'_>,
    root: &RecordedCommit,
    tip: Option<&RecordedCommit>,
    private: bool,
    budget: &mut i64,
    width: usize,
    work: &mut Budget,
) -> Result<(Vec<(i64, String)>, Option<String>), StorageError> {
    const PARENT: &str = "update private line parent";
    let mut line = Vec::new();
    let mut next = tip.map(|tip| (tip.rid, tip.hash.clone()));
    let mut left = None;
    while let Some((rid, hash)) = next {
        line.push((rid, hash));
        let rows = bounded_rows(
            tx,
            "SELECT p.pid,CAST(b.uuid AS BLOB),EXISTS(SELECT 1 FROM private v WHERE v.rid=p.pid),(SELECT NOT EXISTS(SELECT 1 FROM private v WHERE v.rid=p.cid) AND NOT EXISTS(SELECT 1 FROM g_public_receipt r JOIN blob k ON k.uuid=r.native_hash AND r.supporting_root=r.native_hash WHERE k.rid=p.cid)) FROM plink p JOIN blob b ON b.rid=p.pid WHERE p.cid=?1 AND p.isprim=1",
            vec![Value::Integer(rid)],
            1,
            width,
            work,
        )
        .await?;
        let [parent, hash, flag, foreign] = columns(exactly_one(&rows, PARENT)?, PARENT)?;
        // Only the check-ins that Gossil wrote count against the generation.
        if *foreign != Value::Integer(1) {
            *budget -= 1;
        }
        ensure(*budget >= 0, "update private line length")?;
        let parent = integer_value(parent, PARENT)?;
        let hash = text_value(hash, PARENT)?;
        let on_line = if private {
            *flag == Value::Integer(1)
        } else {
            parent != root.rid
        };
        if on_line {
            next = Some((parent, hash));
        } else {
            left = Some(hash);
            next = None;
        }
    }
    Ok((line, left))
}

/// Read one private branch from its leaf back through the first parent of each W,
/// until the first W of the branch, which has the T card `*branch`.
/// # Arguments
/// * `tx` - The transaction.
/// * `tip` - The RID of the leaf.
/// * `budget` - The count of check-ins that the lines may still hold, from the
///   generation.
/// * `width` - The ceiling of one value.
/// * `work` - The operation ledger.
/// # Returns
/// The RID and hash of each W, newest first, and the hash of the check-in that the
/// first W follows.
/// # Errors
/// Refuses a branch longer than the generation allows, and SQL failures.
#[allow(
    clippy::type_complexity,
    reason = "the branch and the version where it leaves come together"
)]
async fn branch_chain(
    tx: &mut WriteTransaction<'_>,
    tip: i64,
    budget: &mut i64,
    width: usize,
    work: &mut Budget,
) -> Result<(Vec<(i64, String)>, String), StorageError> {
    const PARENT: &str = "update private branch parent";
    let mut line = Vec::new();
    let mut next = tip;
    loop {
        let rows = bounded_rows(
            tx,
            "SELECT p.pid,CAST(b.uuid AS BLOB),CAST(c.uuid AS BLOB),EXISTS(SELECT 1 FROM tagxref x WHERE x.rid=p.cid AND x.tagid=8 AND x.srcid=p.cid),(SELECT NOT EXISTS(SELECT 1 FROM private v WHERE v.rid=p.cid) AND NOT EXISTS(SELECT 1 FROM g_public_receipt r JOIN blob k ON k.uuid=r.native_hash AND r.supporting_root=r.native_hash WHERE k.rid=p.cid)) FROM plink p JOIN blob b ON b.rid=p.pid JOIN blob c ON c.rid=p.cid WHERE p.cid=?1 AND p.isprim=1",
            vec![Value::Integer(next)],
            1,
            width,
            work,
        )
        .await?;
        let [parent, hash, own, start, foreign] = columns(exactly_one(&rows, PARENT)?, PARENT)?;
        // Only the check-ins that Gossil wrote count against the generation.
        if *foreign != Value::Integer(1) {
            *budget -= 1;
        }
        ensure(*budget >= 0, "update private line length")?;
        line.push((next, text_value(own, PARENT)?));
        let parent_hash = text_value(hash, PARENT)?;
        if *start == Value::Integer(1) {
            return Ok((line, parent_hash));
        }
        next = integer_value(parent, PARENT)?;
    }
}

/// Give the hash and the date of a version, as Fossil's summary prints them.
/// # Arguments
/// * `tx` - The transaction.
/// * `version` - The version.
/// * `work` - The operation ledger.
/// # Returns
/// The stamp.
/// # Errors
/// Refuses SQL failures.
pub(super) async fn stamp(
    tx: &mut WriteTransaction<'_>,
    version: &RecordedCommit,
    work: &mut Budget,
) -> Result<VersionStamp, StorageError> {
    let rows = bounded_rows(
        tx,
        "SELECT coalesce((SELECT datetime(mtime)||' UTC' FROM event WHERE objid=?1),'')",
        vec![Value::Integer(version.rid)],
        1,
        128,
        work,
    )
    .await?;
    const DATE: &str = "update version date";
    let [date] = columns(exactly_one(&rows, DATE)?, DATE)?;
    let date = text_value(date, DATE)?;
    Ok(VersionStamp {
        hash: version.hash.clone(),
        date,
    })
}

/// Refuse a target tree with a reserved path or, on a file system that ignores case,
/// two paths that differ only in case.
/// # Arguments
/// * `target` - The target version.
/// * `tracking` - The path ceilings.
/// * `folds_case` - Whether the file system ignores case.
/// # Returns
/// Success when every path can be written.
/// # Errors
/// Refuses a path over the ceilings, a reserved path and a case alias.
fn check_target_paths(
    target: &RecordedCommit,
    tracking: TrackingLimits,
    folds_case: bool,
) -> Result<(), StorageError> {
    if target.files.len() > tracking.paths {
        return Err(StorageError::state(format!(
            "the version has {} files, more than the {} files that one checkout may track",
            target.files.len(),
            tracking.paths
        )));
    }
    for file in &target.files {
        capture::checked_path(&file.path, tracking)?;
        if reserved(&file.path) {
            return Err(StorageError::state(format!(
                "the version holds the reserved path {:?}, which Gossil never writes; nothing was changed",
                file.path
            )));
        }
    }
    if folds_case && let Some(path) = case_alias(target.files.iter().map(|file| file.path.as_str()))
    {
        return Err(StorageError::state(format!(
            "the version holds {path:?} and another path that differs only in case, which this file system cannot hold apart; nothing was changed"
        )));
    }
    Ok(())
}

/// The plan of a move.
struct Plan {
    /// Each path of both trees, in path order.
    changes: Vec<FileChange>,
    /// The journal rows.
    steps: Vec<Step>,
    /// The facts of each untracked file that the plan adopted.
    hints: Hints,
}

/// Build the plan of a move, after the checks for edits and for entries in the way.
/// # Arguments
/// * `pass` - The pass over the checkout.
/// * `current` - The version that the checkout is at.
/// * `target` - The target version.
/// * `edits` - The state of each tracked path, from status's rule, and each change of
///   the scope of a recorded file.
/// * `tracking` - The path ceilings.
/// # Returns
/// The plan.
/// # Errors
/// Refuses an edit, a change of scope, an entry in the way and failed system calls,
/// with every path named.
fn build_plan(
    pass: &capture::Pass<'_>,
    current: &RecordedCommit,
    target: &RecordedCommit,
    edits: (&[TrackedChange], &[super::path_scope::ScopeMove], &str),
    tracking: TrackingLimits,
) -> Result<Plan, StorageError> {
    let (states, moves, way_out) = edits;
    let current_files: BTreeMap<&str, &RecordedFile> =
        current.files.iter().map(|f| (f.path.as_str(), f)).collect();
    let target_files: BTreeMap<&str, &RecordedFile> =
        target.files.iter().map(|f| (f.path.as_str(), f)).collect();
    // Find each edit. A missing file is not one.
    let mut edits = Vec::new();
    let mut missing = BTreeSet::new();
    let mut hints = Hints::new();
    for change in states {
        let path = &change.path;
        match change.state {
            TrackedState::Removed => edits.push(format!("  DELETED  {path}")),
            // Status's rule marks a pending addition whose file is gone as missing,
            // and not as added. It is still an addition.
            TrackedState::Added => edits.push(format!("  ADDED    {path}")),
            TrackedState::Missing if !current_files.contains_key(path.as_str()) => {
                edits.push(format!("  ADDED    {path}"))
            }
            TrackedState::Missing => {
                missing.insert(path.as_str());
            }
            TrackedState::Unchanged => (),
            TrackedState::Edited => edits.push(match pass.locate(path)? {
                OnDisk::Leaf { kind, .. } if kind != LeafKind::File => {
                    format!("  EDITED   {path} (now {})", kind.noun())
                }
                _ => format!("  EDITED   {path}"),
            }),
        }
    }
    if !edits.is_empty() || !moves.is_empty() {
        return Err(StorageError::state(unsaved(&edits, (moves, way_out))));
    }
    // The files that the move removes, and that are on disk now.
    let removed: BTreeSet<String> = current_files
        .keys()
        .filter(|path| !target_files.contains_key(*path) && !missing.contains(*path))
        .map(|path| (*path).to_owned())
        .collect();
    let mut in_the_way = Vec::new();
    let mut changes = Vec::new();
    let mut steps = Vec::new();
    let paths: BTreeSet<&str> = current_files
        .keys()
        .chain(target_files.keys())
        .copied()
        .collect();
    for path in paths {
        match (current_files.get(path), target_files.get(path)) {
            (Some(old), Some(new)) => {
                let after = State::Regular(new.hash.clone(), new.mode);
                if missing.contains(path) {
                    if let OnDisk::Blocked { at, kind } = pass.locate(path)? {
                        in_the_way.push(format!("  {at} ({})", kind.noun()));
                        continue;
                    }
                    changes.push(FileChange {
                        path: path.to_owned(),
                        action: FileAction::Update,
                    });
                    steps.push(Step {
                        path: path.to_owned(),
                        before: State::Absent,
                        after,
                    });
                } else if old.hash == new.hash && old.mode == new.mode {
                    changes.push(FileChange {
                        path: path.to_owned(),
                        action: FileAction::Unchanged,
                    });
                } else {
                    let action = if old.hash == new.hash {
                        FileAction::Unchanged
                    } else {
                        FileAction::Update
                    };
                    changes.push(FileChange {
                        path: path.to_owned(),
                        action,
                    });
                    steps.push(Step {
                        path: path.to_owned(),
                        before: State::Regular(old.hash.clone(), old.mode),
                        after,
                    });
                }
            }
            // The path is in one tree at least, so `old` is set here.
            (old, None) => {
                changes.push(FileChange {
                    path: path.to_owned(),
                    action: FileAction::Remove,
                });
                if let Some(old) = old
                    && !missing.contains(path)
                {
                    steps.push(Step {
                        path: path.to_owned(),
                        before: State::Regular(old.hash.clone(), old.mode),
                        after: State::Absent,
                    });
                }
            }
            (None, Some(new)) => {
                let after = State::Regular(new.hash.clone(), new.mode);
                let before = match pass.locate(path)? {
                    OnDisk::Absent => State::Absent,
                    OnDisk::Blocked { at, kind }
                        if kind == LeafKind::File && removed.contains(&at) =>
                    {
                        State::Absent
                    }
                    OnDisk::Blocked { at, kind } => {
                        in_the_way.push(format!("  {at} ({})", kind.noun()));
                        continue;
                    }
                    OnDisk::Leaf {
                        kind: LeafKind::File,
                        ..
                    } => {
                        let parent = pass.parent_for_write(path, false)?.map_err(|at| StorageError::state(format!("the directory {at:?} changed during the command; nothing was changed; run the command again")))?;
                        let (hash, seen) = pass.hash_leaf(&parent, path)?;
                        if hash == new.hash && seen.executable() == new.mode {
                            // The same bytes and mode: the move adopts the file.
                            hints.insert(path.to_owned(), (seen, hash));
                            after.clone()
                        } else {
                            in_the_way.push(format!("  {path} (an untracked file)"));
                            continue;
                        }
                    }
                    OnDisk::Leaf {
                        kind: LeafKind::Directory,
                        ..
                    } => {
                        let below: BTreeSet<String> = removed
                            .iter()
                            .filter(|p| p.starts_with(&format!("{path}/")))
                            .cloned()
                            .collect();
                        // A directory gives way only when the removal of tracked files
                        // empties it. Any other directory is untracked.
                        if below.is_empty() {
                            in_the_way.push(format!("  {path} (a directory)"));
                            continue;
                        } else if pass.holds_only(path, &below, tracking.components)? {
                            State::Directory
                        } else {
                            in_the_way
                                .push(format!("  {path} (a directory with untracked entries)"));
                            continue;
                        }
                    }
                    OnDisk::Leaf { kind, .. } => {
                        in_the_way.push(format!("  {path} ({})", kind.noun()));
                        continue;
                    }
                };
                changes.push(FileChange {
                    path: path.to_owned(),
                    action: FileAction::Add,
                });
                steps.push(Step {
                    path: path.to_owned(),
                    before,
                    after,
                });
            }
        }
    }
    if !in_the_way.is_empty() {
        in_the_way.dedup();
        return Err(StorageError::state(format!(
            "untracked entries are in the way of the version:\n{}\nMove each one aside, then run the command again. Nothing was changed.",
            in_the_way.join("\n")
        )));
    }
    Ok(Plan {
        changes,
        steps,
        hints,
    })
}

/// Write the journal, the tracked rows, the scopes, the native checkout keys and the
/// new heads, and set the checkout to `recovering`.
/// # Arguments
/// * `tx` - The plan transaction.
/// * `checkout` - The checkout.
/// * `before` - The checkout before the move.
/// * `current` - The version that the checkout is at.
/// * `target` - The target version.
/// * `rows` - The tracked rows before the move.
/// * `steps` - The journal rows.
/// * `operation` - The operation ID.
/// * `generation` - The generation before the move.
/// * `pending` - The pending version before the move.
/// * `width` - The ceiling of one value.
/// * `work` - The operation ledger.
/// # Returns
/// Success.
/// # Errors
/// Refuses a checkout that changed and SQL failures.
#[allow(
    clippy::too_many_arguments,
    reason = "the plan transaction writes one state from its parts"
)]
async fn write_plan(
    tx: &mut WriteTransaction<'_>,
    checkout: &str,
    before: &CheckoutView,
    current: &RecordedCommit,
    target: (&RecordedCommit, Option<&RecordedCommit>),
    rows: &BTreeMap<String, Tracked>,
    steps: &[Step],
    operation: &str,
    generation: i64,
    pending: i64,
    width: usize,
    work: &mut Budget,
) -> Result<(), StorageError> {
    let id = || Value::Text(checkout.into());
    let (target, shared_part) = target;
    write_journal(
        tx,
        checkout,
        before,
        checkout_pair(target, shared_part),
        steps,
        operation,
        (generation, pending),
        work,
    )
    .await?;
    // The tracked rows of the target, numbered from 1 in path order. A row that the
    // move leaves alone keeps its time; each other row gets its time when the file is
    // written.
    let written: BTreeSet<&str> = steps.iter().map(|step| step.path.as_str()).collect();
    tx.recording_execute("DELETE FROM g_vfile WHERE checkout_id=?1", vec![id()], work)
        .await?;
    for (index, file) in target.files.iter().enumerate() {
        let (mtime, identity) = match rows.get(&file.path) {
            Some(row) if !written.contains(file.path.as_str()) => (row.mtime, row.identity),
            _ => (0, None),
        };
        let [inode, ctime] = super::signature::Identity::values(identity);
        tx.recording_execute(
            "INSERT INTO g_vfile(checkout_id,id,vid,chnged,deleted,isexe,islink,rid,mrid,mtime,pathname,origname,mhash,inode,ctime) VALUES(?1,?2,?3,0,0,?4,0,?5,?5,?6,?7,NULL,NULL,?8,?9)",
            vec![id(), Value::Integer(index as i64 + 1), Value::Integer(target.rid), Value::Integer(file.mode), Value::Integer(file.rid), Value::Integer(mtime), Value::Text(file.path.clone()), inode, ctime],
            work,
        )
        .await?;
    }
    write_scopes(tx, checkout, current, (target, shared_part), work).await?;
    tx.set_checkout_version(checkout, target, width, work).await
}

/// Give each path of the version that a move reaches the scope that the version gives it.
///
/// A path of a version of the shared line is shared. A path of a private check-in is
/// shared when it is a path of its included S, and private otherwise. The scope of each
/// path of the version before the move goes, and each path of the target gets its own,
/// so a path whose scope differs between the two versions takes the scope of the target.
/// # Arguments
/// * `tx` - The plan transaction.
/// * `checkout` - The checkout.
/// * `current` - The version before the move.
/// * `target` - The version after it, and its included S.
/// * `work` - The operation ledger.
/// # Returns
/// Success.
/// # Errors
/// Refuses SQL failures.
pub(super) async fn write_scopes(
    tx: &mut WriteTransaction<'_>,
    checkout: &str,
    current: &RecordedCommit,
    target: (&RecordedCommit, Option<&RecordedCommit>),
    work: &mut Budget,
) -> Result<(), StorageError> {
    let id = || Value::Text(checkout.into());
    let (target, shared_part) = target;
    let private = shared_part.is_some();
    let shared_paths: BTreeSet<&str> = shared_part
        .map(|part| part.files.iter().map(|file| file.path.as_str()).collect())
        .unwrap_or_default();
    for file in current.files.iter().chain(&target.files) {
        tx.recording_execute(
            "DELETE FROM g_path_scope WHERE checkout_id=?1 AND path=?2",
            vec![id(), Value::Text(file.path.clone())],
            work,
        )
        .await?;
    }
    // A W of a private branch may hold a row of `g_checkin_scope` for a path whose
    // chosen scope differs from that rule.
    let rows =
        if private {
            bounded_rows(
            tx,
            "SELECT CAST(path AS BLOB),CAST(scope AS BLOB) FROM g_checkin_scope WHERE checkin=?1",
            vec![Value::Text(target.hash.clone())],
            target.files.len().saturating_add(1),
            4096_usize.max(target.files.iter().map(|f| f.path.len() + 16).max().unwrap_or(0)),
            work,
        )
        .await?
        } else {
            Vec::new()
        };
    let mut chosen = BTreeMap::new();
    for row in &rows {
        const ROW: &str = "update scope row shape";
        let [path, scope] = columns(row, ROW)?;
        chosen.insert(text_value(path, ROW)?, text_value(scope, ROW)?);
    }
    for file in &target.files {
        let scope = if let Some(scope) = chosen.get(&file.path) {
            scope.as_str()
        } else if private && !shared_paths.contains(file.path.as_str()) {
            "private"
        } else {
            "shared"
        };
        tx.recording_execute(
            "INSERT INTO g_path_scope(checkout_id,path,scope) VALUES(?1,?2,?3)",
            vec![
                id(),
                Value::Text(file.path.clone()),
                Value::Text(scope.into()),
            ],
            work,
        )
        .await?;
    }
    Ok(())
}

/// Give the pending version after an update.
///
/// An update adds 1 to both counters. A checkout that never had a check-in starts at
/// version 0, and its first update lifts the pending version to two above the new
/// generation, as `branch new` does. The lift gives every checkout with a generation
/// the least pending version of a checkout whose first step was a commit.
/// # Arguments
/// * `generation` - The generation before the update.
/// * `pending` - The pending version before the update.
/// # Returns
/// The pending version after the update.
pub(super) fn next_pending(generation: i64, pending: i64) -> i64 {
    pending.saturating_add(1).max(generation.saturating_add(3))
}

/// Write the journal of a move, add 1 to the generation and to the pending version,
/// and set the checkout to `recovering`.
///
/// Update, revert, undo and redo each store their plan through it, in the transaction
/// that also changes the tracked rows.
/// # Arguments
/// * `tx` - The plan transaction.
/// * `checkout` - The checkout.
/// * `before` - The checkout before the move.
/// * `heads` - The shared head and the combined head after the move, from
///   [`checkout_pair`].
/// * `steps` - The journal rows.
/// * `operation` - The operation ID, which names the temporary files.
/// * `counters` - The generation and the pending version before the move.
/// * `work` - The operation ledger.
/// # Returns
/// Success.
/// # Errors
/// Refuses a checkout that changed and SQL failures.
#[allow(
    clippy::too_many_arguments,
    reason = "the journal row holds the counters and heads of both states"
)]
pub(super) async fn write_journal(
    tx: &mut WriteTransaction<'_>,
    checkout: &str,
    before: &CheckoutView,
    heads: (&str, Option<&str>),
    steps: &[Step],
    operation: &str,
    counters: (i64, i64),
    work: &mut Budget,
) -> Result<(), StorageError> {
    let (generation, pending) = counters;
    let id = || Value::Text(checkout.into());
    // The pair after the move: a private version stands beside its included S, and a
    // public one, the root or a check-in of the shared line, is the shared head with no
    // combined head.
    let shared = Value::Text(heads.0.into());
    let combined = heads.1.map_or(Value::Null, |head| Value::Text(head.into()));
    let old_combined = before
        .combined_head
        .clone()
        .map_or(Value::Null, Value::Text);
    tx.recording_execute(
        "INSERT INTO g_journal(checkout_id,operation_id,expected_generation,expected_pending_version,resulting_pending_version,resulting_generation,old_shared,old_combined,new_shared,new_combined,state) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,'pending')",
        vec![id(), Value::Text(operation.into()), Value::Integer(generation), Value::Integer(pending), Value::Integer(next_pending(generation, pending)), Value::Integer(generation + 1), Value::Text(before.shared_head.clone()), old_combined, shared.clone(), combined.clone()],
        work,
    )
    .await?;
    for step in steps {
        let (bk, bh, bm) = step.before.columns();
        let (ak, ah, am) = step.after.columns();
        tx.recording_execute(
            "INSERT INTO g_journal_file(checkout_id,path,before_hash,after_hash,before_mode,after_mode,phase,before_kind,after_kind) VALUES(?1,?2,?3,?4,?5,?6,'pending',?7,?8)",
            vec![id(), Value::Text(step.path.clone()), bh, ah, bm, am, bk, ak],
            work,
        )
        .await?;
    }
    let count = tx
        .recording_execute(
            "UPDATE g_checkout SET shared_head=?7,combined_head=?1,generation=?2,pending_version=?3,availability='recovering' WHERE checkout_id=?4 AND generation=?5 AND pending_version=?6 AND availability='ready'",
            vec![combined, Value::Integer(generation + 1), Value::Integer(next_pending(generation, pending)), id(), Value::Integer(generation), Value::Integer(pending), shared],
            work,
        )
        .await?;
    ensure(count == 1, "update checkout changed")
}

impl WriteTransaction<'_> {
    /// Name a version in the native checkout keys of `g_vvar`, with the fingerprint of
    /// the newest receipt, as Fossil's `db_set_checkout` does.
    /// # Arguments
    /// * `checkout` - The checkout.
    /// * `version` - The version that the checkout is at now.
    /// * `width` - The ceiling of one value.
    /// * `work` - The operation ledger.
    /// # Returns
    /// Success.
    /// # Errors
    /// Refuses a missing key and SQL failures.
    pub(super) async fn set_checkout_version(
        &mut self,
        checkout: &str,
        version: &RecordedCommit,
        width: usize,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        let newest = bounded_scalar(self, "SELECT max(rcvid) FROM rcvfrom", vec![], work).await?;
        let fingerprint = self.recording_fingerprint(newest, width, work).await?;
        for (key, value) in [
            ("checkout", Value::Integer(version.rid)),
            ("checkout-hash", Value::Text(version.hash.clone())),
            ("fingerprint", Value::Text(fingerprint)),
        ] {
            let count = self
                .recording_execute(
                    "UPDATE g_vvar SET value=?1 WHERE checkout_id=?2 AND name=?3",
                    vec![value, Value::Text(checkout.into()), Value::Text(key.into())],
                    work,
                )
                .await?;
            ensure(count == 1, "recording native vvar missing")?;
        }
        Ok(())
    }
}

/// Set the journal and the checkout to `blocked`, and mark the path.
/// # Arguments
/// * `tx` - The transaction of the writes.
/// * `checkout` - The checkout.
/// * `path` - The path that holds bytes of neither state.
/// # Returns
/// Success.
/// # Errors
/// Refuses SQL failures.
async fn block(
    tx: &mut WriteTransaction<'_>,
    checkout: &str,
    path: &str,
) -> Result<(), StorageError> {
    let id = Value::Text(checkout.into());
    tx.execute_bound(
        "UPDATE g_journal_file SET phase='pending' WHERE checkout_id=?1",
        vec![id.clone()],
    )
    .await?;
    tx.execute_bound(
        "UPDATE g_journal_file SET phase='blocked' WHERE checkout_id=?1 AND path=?2",
        vec![id.clone(), Value::Text(path.into())],
    )
    .await?;
    tx.execute_bound(
        "UPDATE g_journal SET state='blocked' WHERE checkout_id=?1",
        vec![id.clone()],
    )
    .await?;
    tx.execute_bound(
        "UPDATE g_checkout SET availability='blocked' WHERE checkout_id=?1",
        vec![id],
    )
    .await?;
    Ok(())
}

/// The path and the reason of a conflict that stops the writes.
type Conflict = (String, String);

/// Say whether a journal writes a file below a path, so that the path is a directory
/// in its after state.
/// # Arguments
/// * `steps` - The journal rows.
/// * `path` - The path.
/// # Returns
/// Whether a row writes a file below the path.
fn makes_below(steps: &[Step], path: &str) -> bool {
    let prefix = format!("{path}/");
    steps
        .iter()
        .any(|step| step.path.starts_with(&prefix) && matches!(step.after, State::Regular(..)))
}

/// Run the writes of a journal, in the order of the module documentation.
///
/// It checks each row against its state before and its state after. So a second run
/// after a crash finishes what the first began, and changes nothing that the first
/// finished.
/// # Arguments
/// * `tx` - The transaction, which holds the write lock.
/// * `principal` - The owner, for the reads of content.
/// * `checkout` - The checkout, whose saved rows hold the bytes that the repository
///   lacks.
/// * `pass` - The pass over the checkout.
/// * `operation` - The operation ID, which names the temporary files.
/// * `steps` - The journal rows, in path order.
/// * `hints` - The facts of each untracked file that the plan adopted.
/// * `work` - The operation ledger.
/// # Returns
/// The facts of each file in its final state by path, or the first conflict.
/// # Errors
/// Refuses failed system calls and SQL.
#[allow(
    clippy::too_many_arguments,
    reason = "the writes need the owner, the checkout, the pass and the plan"
)]
async fn run_steps(
    tx: &mut WriteTransaction<'_>,
    principal: &crate::storage::policy::Principal,
    checkout: &str,
    pass: &capture::Pass<'_>,
    operation: &str,
    steps: &[Step],
    hints: &Hints,
    work: &mut Budget,
) -> Result<Result<Vec<(String, Seen)>, Conflict>, StorageError> {
    let conflict = |path: &str, reason: String| Ok(Err((path.to_owned(), reason)));
    // Say whether a regular file holds the bytes of a state, by its facts when the
    // plan adopted it and by its hash otherwise. With `exact`, its executable bit must
    // be that of the state too, because a changed bit is an edit.
    let matches = |parent: &write::WriteParent,
                   path: &str,
                   seen: &Seen,
                   state: &State,
                   exact: bool|
     -> Result<Option<Seen>, StorageError> {
        let State::Regular(hash, mode) = state else {
            return Ok(None);
        };
        if hints
            .get(path)
            .is_some_and(|(facts, found)| facts == seen && found == hash)
            && seen.executable() == *mode
        {
            return Ok(Some(seen.clone()));
        }
        let (found, now) = pass.hash_leaf(parent, path)?;
        Ok((found == *hash && (!exact || now.executable() == *mode)).then_some(now))
    };
    // 1. Remove each file that the target drops.
    let mut emptied = BTreeSet::new();
    for step in steps.iter().filter(|step| step.after == State::Absent) {
        let path = step.path.as_str();
        let parent = match pass.parent_for_write(path, false)? {
            Ok(parent) => parent,
            // A directory of the path is gone or is a file: nothing is at the path.
            Err(_) => continue,
        };
        match pass.leaf(&parent, path)? {
            OnDisk::Absent | OnDisk::Blocked { .. } => (),
            OnDisk::Leaf {
                kind: LeafKind::File,
                seen,
            } => {
                let found = matches(&parent, path, &seen, &step.before, true)?;
                let Some(found) = found else {
                    return conflict(path, "the file holds bytes of neither version".into());
                };
                write::hook("remove", path)?;
                if let Some(reason) = pass.remove_leaf(&parent, path, &found)? {
                    return conflict(path, reason);
                }
            }
            // A directory where the journal writes a file below the path is one that an
            // earlier run of this journal made, after it removed the file. The removal
            // is done, and nothing is changed here.
            OnDisk::Leaf {
                kind: LeafKind::Directory,
                ..
            } if makes_below(steps, path) => (),
            OnDisk::Leaf { kind, .. } => {
                return conflict(path, format!("the path is now {}", kind.noun()));
            }
        }
        let mut directory = path;
        while let Some((above, _)) = directory.rsplit_once('/') {
            emptied.insert(above.to_owned());
            directory = above;
        }
    }
    // 2. Remove each directory where the target puts a file. It must be empty now.
    for step in steps.iter().filter(|step| step.before == State::Directory) {
        let path = step.path.as_str();
        let mut below: Vec<&String> = emptied
            .iter()
            .filter(|dir| dir.starts_with(&format!("{path}/")))
            .collect();
        below.sort_by_key(|dir| std::cmp::Reverse(dir.matches('/').count()));
        for dir in below {
            pass.remove_directory(dir)?;
        }
        if !pass.remove_directory(path)?
            && matches!(
                pass.locate(path)?,
                OnDisk::Leaf {
                    kind: LeafKind::Directory,
                    ..
                }
            )
        {
            return conflict(path, "the directory holds an untracked entry".into());
        }
    }
    // 3. Write each file of the target that differs.
    let mut written = Vec::new();
    for step in steps {
        let State::Regular(hash, mode) = &step.after else {
            continue;
        };
        let path = step.path.as_str();
        let executable = *mode == 1;
        let parent = match pass.parent_for_write(path, true)? {
            Ok(parent) => parent,
            Err(at) => return conflict(path, format!("{at:?} is not a directory")),
        };
        let temp = temp_name(operation, path)?;
        let mut content: Option<Vec<u8>> = None;
        // A temporary file of an earlier run goes first, but only when it is a prefix
        // of the content, so that it can only be the file that the update began.
        if pass.holds_name(&parent, &temp)? {
            let bytes = tx
                .step_content(principal, checkout, path, hash, work)
                .await?;
            if !pass.clear_temp(&parent, &temp, &bytes)? {
                return conflict(
                    path,
                    format!(
                        "an unknown file {:?} is in its directory",
                        temp.to_string_lossy()
                    ),
                );
            }
            content = Some(bytes);
        }
        let replace = match pass.leaf(&parent, path)? {
            OnDisk::Absent | OnDisk::Blocked { .. } => None,
            OnDisk::Leaf {
                kind: LeafKind::File,
                seen,
            } => {
                if let Some(now) = matches(&parent, path, &seen, &step.after, false)? {
                    if now.executable() == *mode {
                        written.push((path.to_owned(), now));
                        continue;
                    }
                    // Only the planned change of the bit, from the bit of the old
                    // version, may be made here. Any other bit is an edit.
                    let planned = matches!(&step.before, State::Regular(old, bit) if old == hash && *bit == now.executable());
                    if !planned {
                        return conflict(path, "its executable bit was changed".into());
                    }
                    // The same bytes with another executable bit.
                    write::hook("mode", path)?;
                    match pass.set_mode(&parent, path, &now, executable)? {
                        Ok(seen) => {
                            written.push((path.to_owned(), seen));
                            continue;
                        }
                        Err(reason) => return conflict(path, reason),
                    }
                }
                match matches(&parent, path, &seen, &step.before, true)? {
                    Some(found) => Some(found),
                    None => {
                        return conflict(path, "the file holds bytes of neither version".into());
                    }
                }
            }
            OnDisk::Leaf { kind, .. } => {
                return conflict(path, format!("the path is {}", kind.noun()));
            }
        };
        let bytes = match content {
            Some(bytes) => bytes,
            None => {
                tx.step_content(principal, checkout, path, hash, work)
                    .await?
            }
        };
        write::hook("install", path)?;
        match pass.install(&parent, path, &temp, &bytes, executable, replace.as_ref())? {
            Installed::Done(seen) => written.push((path.to_owned(), seen)),
            Installed::Conflict(reason) => return conflict(path, reason),
        }
        drop(bytes);
        write::hook("installed", path)?;
    }
    // 4. Remove each directory that the removals left empty, deepest first, as
    // Fossil does. A directory that holds anything stays.
    let mut emptied: Vec<String> = emptied.into_iter().collect();
    emptied.sort_by_key(|dir| std::cmp::Reverse(dir.matches('/').count()));
    for dir in &emptied {
        pass.remove_directory(dir)?;
    }
    Ok(Ok(written))
}

#[cfg(test)]
mod tests {
    //! Check name selection, reserved paths and case aliases without a repository.
    use super::*;

    /// Give a line of three check-ins and the root.
    fn line() -> Vec<LineVersion> {
        let version = |rid: i64, hash: String, index: usize| LineVersion {
            rid,
            hash,
            prev: (index < 3).then_some(index + 1),
            next: index.checked_sub(1),
            branch_tip: None,
        };
        vec![
            version(4, "abcd1111".repeat(8), 0),
            version(3, "abce2222".repeat(8), 1),
            version(2, "f0003333".repeat(8), 2),
            version(1, "0000".repeat(16), 3),
        ]
    }

    /// A carried pair refuses a private file of L whose path its S holds, as a file or
    /// as a directory, and otherwise holds the files of S and the private files of L.
    #[test]
    fn a_carry_refuses_a_path_that_the_shared_version_holds() {
        let file = |path: &str, rid| RecordedFile {
            path: path.into(),
            hash: String::new(),
            rid,
            mode: 0,
        };
        let commit = |rid: i64, files| RecordedCommit {
            rid,
            hash: format!("{rid:064}"),
            date: vec![],
            julian: 0.0,
            receipt: rid,
            files,
            parents: vec![],
        };
        let included = commit(2, vec![file("s", 10)]);
        let private = commit(3, vec![file("p", 11), file("s", 10)]);
        let carried = carry(&private, &included, &commit(4, vec![file("s", 12)])).unwrap();
        let paths: Vec<&str> = carried.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["p", "s"]);
        assert_eq!(carried.rid, 3);
        for shared in [
            commit(4, vec![file("p", 12)]),
            commit(4, vec![file("p/x", 12)]),
        ] {
            let error = carry(&private, &included, &shared).err().unwrap().operation;
            assert!(error.contains("as a shared file or directory"), "{error}");
            assert!(error.contains("\n  p"), "{error}");
        }
    }

    /// A refusal with both an edit and a change of scope lists the edit lines, then the
    /// `SCOPE` lines, then the way out of an edit and the way out of a change of scope.
    #[test]
    fn unsaved_lists_edits_then_moves_then_both_ways_out() {
        use super::super::{PathScope, ScopeMove};
        let edits = ["  EDITED   a.txt".to_owned(), "  MISSING  b.txt".to_owned()];
        let moves = [
            ScopeMove {
                path: "c.txt".into(),
                recorded: PathScope::Private,
                chosen: PathScope::Shared,
            },
            ScopeMove {
                path: "d.txt".into(),
                recorded: PathScope::Shared,
                chosen: PathScope::Private,
            },
        ];
        assert_eq!(
            unsaved(&edits, (&moves, MOVES)),
            format!(
                "there are unsaved changes in the current check-out:\n  EDITED   a.txt\n  MISSING  b.txt\n  SCOPE    c.txt (private>shared)\n  SCOPE    d.txt (shared>private)\n{EDITS}\n{MOVES}"
            )
        );
        // On a private branch, the way out names a plain commit.
        assert!(unsaved(&[], (&moves, BRANCH_MOVES)).ends_with(BRANCH_MOVES));
        assert!(!BRANCH_MOVES.contains("--scope shared"));
    }

    /// A suggested command writes a plain path as it is, and quotes any other path, so
    /// that the shell reads each one back as the same single word.
    #[test]
    fn shell_word_quotes_a_path_that_the_shell_would_split() {
        use super::super::recording::shell_word;
        assert_eq!(
            shell_word("src/a-b_c.d+e,f:g@h%i=j"),
            "src/a-b_c.d+e,f:g@h%i=j"
        );
        assert_eq!(shell_word("my notes"), "'my notes'");
        assert_eq!(shell_word("it's"), "'it'\\''s'");
        assert_eq!(shell_word(""), "''");
        for path in [
            "my notes", "it's", "$HOME", "a;b", "*", "x\ny", "café", "-n", "",
        ] {
            let script = format!("printf %s {}", shell_word(path));
            let output = std::process::Command::new("sh")
                .args(["-c", &script])
                .output()
                .unwrap();
            assert_eq!(output.stdout, path.as_bytes(), "{path:?}");
        }
    }

    /// Each keyword and hash selects its version, a branch or tag name waits for its
    /// lookup, and each refusal names what works.
    #[test]
    fn names_select_versions_of_the_line() {
        let line = line();
        let at = |name: Option<&str>, current: usize, trunk: usize| {
            select(name, &line, current, trunk).unwrap().index()
        };
        assert_eq!(select(Some("main"), &line, 0, 3).unwrap().index(), None);
        let refusal = |name: &str, current: usize| {
            select(Some(name), &line, current, 3).unwrap_err().operation
        };
        assert_eq!(at(None, 2, 3), Some(0));
        assert_eq!(at(Some("tip"), 2, 3), Some(0));
        assert_eq!(at(Some("latest"), 2, 3), Some(0));
        assert_eq!(at(Some("current"), 2, 3), Some(2));
        assert_eq!(at(Some("prev"), 2, 3), Some(3));
        assert_eq!(at(Some("previous"), 0, 3), Some(1));
        assert_eq!(at(Some("next"), 2, 3), Some(1));
        assert_eq!(at(Some("F000"), 0, 3), Some(2));
        assert_eq!(at(Some(&"0000".repeat(16)), 0, 3), Some(3));
        assert!(refusal("prev", 3).contains("no previous"));
        assert!(refusal("next", 0).contains("no next"));
        // trunk names the tip of the shared line: the root beside a private line.
        assert_eq!(at(Some("trunk"), 0, 3), Some(3));
        assert_eq!(at(Some("trunk"), 3, 0), Some(0));
        // A name that is not a keyword or a hash is a branch or tag name.
        for (name, symbol, scope) in [
            ("main", "main", NameScope::Either),
            ("abc", "abc", NameScope::Either),
            ("ab", "ab", NameScope::Either),
            ("private:wip", "wip", NameScope::Private),
            ("shared:abcd", "abcd", NameScope::Shared),
            ("tag:trunk", "trunk", NameScope::Either),
        ] {
            assert_eq!(
                select(Some(name), &line, 0, 3).unwrap(),
                Selected::Symbol {
                    name: symbol,
                    scope
                },
                "{name}"
            );
        }
        assert_eq!(at(Some("abcd"), 0, 3), Some(0));
        // A hexadecimal name that matches no version is then read as a branch or tag
        // name, and keeps the refusal of the hash for when no check-in has the name.
        for name in ["abc1", "abcf"] {
            assert_eq!(
                select(Some(name), &line, 0, 3).unwrap(),
                Selected::Unmatched {
                    name,
                    error: format!(
                        "no version of the line of this checkout matches {name:?}. {NAMES}"
                    ),
                }
            );
            assert!(NAMES.contains("tip, latest, trunk"));
        }
        // A check-in that a name selects must be on the lines.
        assert_eq!(position(&line, "v1", &line[2].hash).unwrap(), 2);
        let error = position(&line, "v1", "ffff").unwrap_err().operation;
        assert_eq!(
            error,
            "the name \"v1\" selects check-in ffff, which is not on a line of this checkout"
        );
        let two: Vec<LineVersion> = [
            (2, "abcd1".repeat(12) + "abcd"),
            (1, "abcd2".repeat(12) + "abcd"),
        ]
        .into_iter()
        .map(|(rid, hash)| LineVersion {
            rid,
            hash,
            prev: None,
            next: None,
            branch_tip: None,
        })
        .collect();
        assert!(
            select(Some("abcd"), &two, 0, 1)
                .unwrap_err()
                .operation
                .contains("2 versions")
        );
        assert!(crate::storage::unsupported(
            &select(Some("teammate2:fix"), &line, 0, 3).unwrap_err()
        ));
    }

    #[test]
    fn reserved_paths_and_case_aliases_are_found() {
        for path in [
            ".gossil/x",
            "a/.GOSSIL/b",
            "_FOSSIL_",
            "a/.fslckout",
            "x/_fossil_-wal",
        ] {
            assert!(reserved(path), "{path}");
        }
        for path in ["a/b", ".gossilx", "fossil", "a/.fos"] {
            assert!(!reserved(path), "{path}");
        }
        assert_eq!(case_alias(["a/B", "a/b"].into_iter()), Some("a/b"));
        assert_eq!(case_alias(["A/x", "a"].into_iter()), Some("a"));
        assert_eq!(case_alias(["a/b", "a/c"].into_iter()), None);
    }

    /// The temporary name is the same for the same operation and path, and differs
    /// for another path.
    #[test]
    fn temporary_names_are_stable() {
        let one = temp_name("op", "a/b").unwrap();
        assert_eq!(one, temp_name("op", "a/b").unwrap());
        assert_ne!(one, temp_name("op", "a/c").unwrap());
        assert!(one.to_str().unwrap().starts_with(".gossil-tmp-"));
        assert_eq!(one.to_str().unwrap().len(), ".gossil-tmp-".len() + 16);
    }
}

#[cfg(test)]
#[path = "../../../tests/support/storage_update.rs"]
mod engine_tests;
