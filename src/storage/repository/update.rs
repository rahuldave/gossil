//! Move the working copy to another version of any branch, and write its files.
//!
//! `gos v update` and `gos v checkout` share this engine. It never loses an
//! uncommitted edit or an untracked file. It refuses a checkout with an edit, and an
//! untracked entry where the version puts a file, before it writes anything.
//!
//! The engine writes in the order of the checkout amendment:
//!
//! 1. One write transaction checks the checkout and builds the plan. It writes the
//!    journal, the new `g_vfile` rows, the `g_vvar` rows and the new head. It adds 1
//!    to the generation and to the pending version, sets the checkout to
//!    `recovering`, and commits.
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
    /// `trunk`, so a new working copy holds no private file unless VERSION names a
    /// private check-in. It clears the saved state of undo, as `fossil open` does.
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
    /// The value of `--compartment NAME`. `main` moves the code only, and the name of a
    /// compartment moves that compartment only, to the tip of its branch or to the check-in
    /// that `version` names. `None` moves every part, as the module documentation says.
    pub compartment: Option<&'a str>,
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
    /// Each compartment that the move brought to the tip of its branch, in the order of
    /// its registry ID. A plain `update` and the first update of `open` take in each one
    /// whose branch is ahead of the working copy.
    pub taken: Vec<super::take_in::TakenIn>,
    /// Each note of the move, such as a point whose C differs from the paired C of its
    /// code member, one line each.
    pub notes: Vec<String>,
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

use super::change_at::PointVersion;
use super::compartment_read::ReadScope;
use super::version_name::{self, NAMES, Name, NameScope};

/// The way out of a checkout with an edit.
const EDITS: &str = "Commit the edits with gos v commit, or drop each one with gos v revert --path PATH, which gos v undo can take back, then run the command again.";

/// Give the refusal of a command that would lose an edit.
/// # Arguments
/// * `edits` - One line for each edit.
/// # Returns
/// The message: one line for each edit, then the way out.
pub(super) fn unsaved(edits: &[String]) -> String {
    format!(
        "there are unsaved changes in the current check-out:\n{}\n{EDITS}",
        edits.join("\n")
    )
}

/// One version of the branches of the history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LineVersion {
    /// The RID.
    pub(super) rid: i64,
    /// The full hash.
    pub(super) hash: String,
    /// The index of its first parent, which `prev` selects.
    pub(super) prev: Option<usize>,
    /// The index of the next version of its branch, which `next` selects.
    pub(super) next: Option<usize>,
    /// For a check-in of a branch other than `trunk`, the index of the leaf of its
    /// branch, which plain `update` selects.
    pub(super) branch_tip: Option<usize>,
}

/// What a name selects before a branch or tag name is looked up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Selected<'a> {
    /// The index of the version.
    Index(usize),
    /// The name `tip`: the newest check-in, which [`Line::select`] looks up.
    Tip,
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

/// Pick the version that a keyword or a hash selects among the versions.
/// # Arguments
/// * `name` - The name, or `None` for the leaf of the branch of the working copy.
/// * `line` - The versions: `trunk` newest first, then the shared root, then the other
///   branches.
/// * `current` - The index of the version that the working copy is at.
/// * `trunk` - The index of the tip of `trunk`, or of the root when `trunk` has no
///   check-in.
/// # Returns
/// The index of the selected version, or the branch or tag name to look up.
/// # Errors
/// Refuses `prev` at the root, `next` at the tip, a hash prefix of no version or of
/// two, `point:PREFIX` with the words of [`version_name::no_point`], and the refusals
/// of [`version_name::parse`].
pub(super) fn select<'a>(
    name: Option<&'a str>,
    line: &[LineVersion],
    current: usize,
    trunk: usize,
) -> Result<Selected<'a>, StorageError> {
    // Plain `update` stays on the branch of the working copy, at its leaf.
    let Some(name) = name else {
        return Ok(Selected::Index(
            line.get(current)
                .and_then(|version| version.branch_tip)
                .unwrap_or(trunk),
        ));
    };
    let prefix = match version_name::parse(name)? {
        Name::Tip => return Ok(Selected::Tip),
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
                        "the working copy is at the leaf of its branch, which has no next version",
                    )
                });
        }
        Name::Symbol { name, scope } => return Ok(Selected::Symbol { name, scope }),
        // `update`, `checkout`, `cat`, `diff` and `fork` resolve a point before they select.
        Name::Point(_) => return Err(version_name::no_point(name)),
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
            error: format!("no version of the history matches {name:?}. {NAMES}"),
        }),
        _ => Err(StorageError::state(format!(
            "the prefix {name:?} names {} versions; give more digits",
            found.len()
        ))),
    }
}

/// Give the version that a retry of a move names once the plan is stored.
///
/// A move of one compartment names the C that it moves to, so that a retry names it too
/// and moves nothing more. A move that takes nothing names the C that the working copy
/// shows, as `current`. A point names one C for good, so a retry names the point again.
///
/// # Arguments
///
/// * `version` - The version of the command line.
/// * `compartment` - The value of `--compartment`, if any.
/// * `taken` - The C that the move of one compartment takes, if any.
/// * `to` - The hash of the version of the code that the move goes to.
///
/// # Returns
///
/// The version name of the retry.
fn planned_name(
    version: Option<&str>,
    compartment: Option<&str>,
    taken: Option<&str>,
    to: &str,
) -> String {
    match (version, compartment) {
        (Some(name), _) if name.starts_with(version_name::POINT) => name.to_owned(),
        (_, Some(name)) if name != "main" => taken.unwrap_or("current").to_owned(),
        _ => to.to_owned(),
    }
}

/// Build the note that a check-in C of a point differs from the notes that a working copy
/// shows after a move to the point.
///
/// The note names the commands that read and write the notes of that C. Revert takes no
/// point, so the note names `revert -r` with the hash of the C. That revert writes each
/// working file of the compartment that the working copy tracks and the C holds, as it is
/// in that C. A working copy that shows no check-in of the compartment tracks no working
/// file of it, so that revert would write nothing, and the note names only `cat`.
/// # Arguments
/// * `address` - The address of the point.
/// * `member` - The hash of the C that the point names.
/// * `name` - The name of the compartment.
/// * `shows_c` - True when the working copy shows a C of the compartment.
/// * `fork` - True for the new working copy of a fork, false for the working copy of a
///   move.
/// # Returns
/// The note.
pub(super) fn point_note(
    address: &str,
    member: &str,
    name: &str,
    shows_c: bool,
    fork: bool,
) -> String {
    let (copy, tracks, onto, there) = if fork {
        (
            "the new working copy",
            "the new working copy",
            "the new branch",
            " in the new working copy",
        )
    } else {
        (
            "the working copy now",
            "the working copy",
            "the current path",
            "",
        )
    };
    let look = format!(
        "To look at the notes of the point, run gos v cat -r {address} --compartment {name} --path PATH"
    );
    if shows_c {
        format!(
            "the point {address} names the check-in {member} of the compartment {name}, and {copy} shows another check-in of {name}. {look}; to write the bytes of that check-in into each working file of {name} that {tracks} tracks and that check-in holds, on {onto}, run gos v revert -r {member} --compartment {name}{there}"
        )
    } else {
        format!(
            "the point {address} names the check-in {member} of the compartment {name}, and {copy} shows no check-in of {name}. {look}; no revert writes them while the working copy shows no check-in of {name}"
        )
    }
}

/// Refuse a move to a point with no one check-in of the code, and name the commands that
/// read and write the notes of each check-in C of the point.
///
/// Revert takes no point, so the refusal names `revert -r` with the hash of each C whose
/// compartment the working copy shows a check-in of. In a compartment that the working copy
/// shows no check-in of, it tracks no working file, so that revert would write nothing.
/// # Arguments
/// * `command` - The command.
/// * `point` - The members of the point.
/// * `shows_c` - The registry ID of each compartment of which the working copy shows a C.
/// # Returns
/// The refusal, of status 1.
fn no_code_member(command: &str, point: &PointVersion, shows_c: &BTreeSet<String>) -> StorageError {
    let address = &point.address;
    let each: Vec<String> = point
        .checkins
        .iter()
        .filter(|member| shows_c.contains(&member.compartment))
        .map(|member| {
            format!(
                "gos v revert -r {} --compartment {}",
                member.hash, member.name
            )
        })
        .collect();
    let next = if point.checkins.is_empty() {
        ", and it names no check-in of a compartment".to_owned()
    } else if each.is_empty() {
        format!(". To look at its notes, run gos v cat -r {address} --compartment NAME --path PATH")
    } else {
        format!(
            ". To look at its notes, run gos v cat -r {address} --compartment NAME --path PATH; to write the bytes of a check-in C of the point into each working file of its compartment that this working copy tracks and the C holds, run {}",
            each.join(" or ")
        )
    };
    StorageError::state(format!(
        "{command} {address}: the point names no one check-in of the code, so {command} has no version of the code to move to{next}; nothing was changed"
    ))
}

/// Choose the member of a point that `update` or `checkout` moves to.
///
/// With `--compartment main`, the move takes the one check-in of the code that the point
/// names, such as the check-in that `gos v commit --change` wrote. With `--compartment
/// NAME`, it takes the C of NAME. With no option, the point must have one check-in member,
/// of the code or of a compartment, which the move takes.
/// # Arguments
/// * `command` - The command, for the refusals.
/// * `scope` - The scope that `--compartment` names.
/// * `point` - The members of the point.
/// # Returns
/// The scope of the one part, and the hash of its check-in.
/// # Errors
/// Refuses the scopes above, a point with no check-in of the part, and a point with two or
/// more check-ins and no option.
fn point_member(
    command: &str,
    scope: ReadScope,
    point: &PointVersion,
) -> Result<(ReadScope, String), StorageError> {
    let refused = |what: String| {
        StorageError::state(format!(
            "{command} {}: {what}; nothing was changed",
            point.address
        ))
    };
    let member = match &scope {
        ReadScope::Code => {
            return match point.code.as_slice() {
                [hash] => Ok((ReadScope::Code, hash.clone())),
                _ => Err(refused(format!(
                    "--compartment main moves the code, and the point {}; {}",
                    point.no_code(),
                    point.code_words()
                ))),
            };
        }
        ReadScope::One { id, name } => {
            point.one_of(id).map_err(|why| refused(why.to_string()))?;
            point
            .checkins
            .iter()
            .find(|member| member.compartment == *id)
            .ok_or_else(|| {
                refused(format!(
                    "the point names no check-in of the compartment {name}. It names a check-in of: {}",
                    point.names()
                ))
            })?
        }
        ReadScope::Every => match (point.checkins.as_slice(), point.code.as_slice()) {
            ([one], []) => one,
            ([], [hash]) => return Ok((ReadScope::Code, hash.clone())),
            ([], []) => {
                return Err(refused(format!(
                    "the point names no check-in of a compartment and none of the code, so {command} has no version to move to; {}",
                    point.code_words()
                )));
            }
            (_, []) => {
                return Err(refused(format!(
                    "the point names a check-in of each of {}; give --compartment NAME to move one of them",
                    point.names()
                )));
            }
            _ => {
                return Err(refused(format!(
                    "the point names a check-in of the code and of each of {}; give --compartment NAME to move one of them, main for the code",
                    point.names()
                )));
            }
        },
    };
    Ok((
        ReadScope::One {
            id: member.compartment.clone(),
            name: member.name.clone(),
        },
        member.hash.clone(),
    ))
}

/// Find the position of a check-in that a name selects among the versions.
/// # Arguments
/// * `versions` - The versions.
/// * `name` - The name, for the refusal.
/// * `hash` - The hash of the check-in.
/// # Returns
/// The index of the version.
/// # Errors
/// Refuses a check-in that is not on a branch of the history.
fn position(versions: &[LineVersion], name: &str, hash: &str) -> Result<usize, StorageError> {
    versions
        .iter()
        .position(|version| version.hash == hash)
        .ok_or_else(|| {
            StorageError::state(format!(
                "the name {name:?} selects check-in {hash}, which is not on a branch of the history"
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
pub(super) fn reserved(path: &str) -> bool {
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
pub(super) const FOLDS_CASE: bool = cfg!(target_os = "macos");

impl LocalOwnerRepository {
    /// Move the working copy to a version of any branch and write its files.
    ///
    /// The working copy must have no changed file or executable bit, and no pending
    /// addition or removal. A pending addition whose file is missing counts as an
    /// addition. A missing recorded file is not an edit, and the move writes it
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
    /// an edit, an untracked entry in the way and a reserved path. In Gossil alone
    /// it also refuses a pending addition of a compartment that the move leaves at
    /// no check-in, because the version has no paired C or because its code holds a
    /// working file of the compartment. A symlink in the target gives an
    /// unsupported refusal, for which the CLI exits 69. A path that holds bytes of
    /// neither state during the writes stops the update, and so do failed system
    /// calls and SQL.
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
            let command = match request.kind {
                MaterializeKind::Checkout => "checkout",
                MaterializeKind::Update | MaterializeKind::Open => "update",
            };
            // `--compartment` limits the move to one part (D1 of the compartment
            // addressing amendment). A compartment moves alone, and the code stays.
            let scope = tx.read_scope(command, request.compartment, &mut work).await?;
            // In Gossil alone a move takes the code and each compartment to the paired C of
            // the version, so a move of one part alone is gone (CBR-06).
            let targets = tx.checkout_targets(checkout, &mut work).await?;
            let alone = targets == super::compartment_branch::Targets::Alone;
            if alone && request.compartment.is_some() {
                return Err(StorageError::unsupported(format!(
                    "{command} --compartment is gone in Gossil alone: a move of one part would leave the other parts off the notes of their version. To look at the notes of a version, run gos v cat -r VERSION --compartment NAME --path PATH or gos v diff -r VERSION --compartment NAME. To bring them onto the current path, run gos v revert -r VERSION --compartment NAME, which undo takes back; nothing was changed"
                )));
            }
            // In Gossil alone `point:PREFIX` moves the code to the code member of the point,
            // and each compartment to the paired C of that member.
            let mut point_members: Option<(String, Vec<(String, String)>)> = None;
            // Elsewhere it names the C of one compartment, which the move takes as
            // `--compartment NAME HASH` does.
            let (scope, member) = match request.version.and_then(|name| name.strip_prefix(version_name::POINT)) {
                Some(prefix) if alone => {
                    let point = tx.point_version(&version_name::point_prefix(prefix)?, &mut work).await?;
                    let [hash] = point.code.as_slice() else {
                        let mut shows_c = BTreeSet::new();
                        for member in &point.checkins {
                            if bounded_scalar(&mut tx, "SELECT count(*) FROM g_checkout_compartment WHERE checkout_id=?1 AND compartment_id=?2 AND head IS NOT NULL", vec![Value::Text(checkout.into()), Value::Text(member.compartment.clone())], &mut work).await? > 0 {
                                shows_c.insert(member.compartment.clone());
                            }
                        }
                        return Err(no_code_member(command, &point, &shows_c));
                    };
                    let members = point.checkins.iter().map(|member| (member.compartment.clone(), member.hash.clone())).collect();
                    point_members = Some((point.address.clone(), members));
                    (scope, Some(hash.clone()))
                }
                Some(prefix) => {
                    let point = tx.point_version(&version_name::point_prefix(prefix)?, &mut work).await?;
                    // The admission of a write refuses a check-in whose bytes the SQLite
                    // file lacks, as a phantom, so the member is held here.
                    let (scope, hash) = point_member(command, scope, &point)?;
                    (scope, Some(hash))
                }
                None => (scope, None),
            };
            let part = match &scope {
                ReadScope::One { id, .. } => Some(id.clone()),
                ReadScope::Every | ReadScope::Code => None,
            };
            // Fossil's update takes "current" as if no version were given.
            let name = match (request.kind, member.as_deref().or(request.version)) {
                (MaterializeKind::Update, Some("current")) if part.is_none() => None,
                (_, name) => name,
            };
            let target_index = match name {
                _ if part.is_some() => line.current,
                None if request.kind == MaterializeKind::Open => line.trunk,
                None => line.plain_target(),
                Some(name) => line.select(&mut tx, Some(name), limits.parser.input_bytes, &mut work).await?,
            };
            let current = line
                .version(&mut tx, &self.principal, line.current, limits, &mut work, &mut parse)
                .await?;
            let target = line
                .version(&mut tx, &self.principal, target_index, limits, &mut work, &mut parse)
                .await?;
            tx.refuse_unshowable("update", &target, None).await?;
            tx.validate_recorded_tracking(
                checkout,
                &current,
                line.walk.generation,
                line.walk.pending,
                limits,
                &mut work,
            )
            .await?;
            let from = stamp(&mut tx, &current, &mut work).await?;
            let to = stamp(&mut tx, &target, &mut work).await?;
            let tree: Vec<String> = target.files.iter().map(|file| file.path.clone()).collect();
            check_target_paths(&target, tracking, FOLDS_CASE)?;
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
            // A version of the code moves the code only, and leaves each working file of a
            // compartment as it is, so an edit of one does not stop it. A version that
            // holds the path of such a working file is refused.
            let owned = tx.owned_paths(checkout, tracking, &mut work).await?;
            // In Gossil alone a move of the whole working copy to a version whose code
            // holds such a path, as a pulled stock check-in may, takes the path as code.
            // Its compartment moves to no C and stays there, held back, until the user
            // ends the state (CBR-06, CBR-T26).
            let converts = alone && part.is_none();
            let owners = if converts {
                tx.owner_of_paths(checkout, &mut work).await?
            } else {
                BTreeMap::new()
            };
            let mut converted: BTreeMap<String, String> = BTreeMap::new();
            for file in target.files.iter().filter(|file| owned.contains(&file.path)) {
                let Some(id) = owners.get(&file.path) else {
                    return Err(StorageError::state(format!(
                        "the version {} holds {:?}, which this working copy tracks for a compartment; nothing was changed. Run gos v rm --path {:?} and commit, which keeps the working file, then move the working file aside",
                        target.hash, file.path, file.path
                    )));
                };
                converted.insert(file.path.clone(), id.clone());
            }
            // The other working files of such a compartment leave the working copy with
            // its C. One below or above a path of the version cannot, in one move.
            let target_code: BTreeSet<String> =
                target.files.iter().map(|file| file.path.clone()).collect();
            if let Some((path, clash)) = owners.iter().find_map(|(path, id)| {
                converted.values().any(|held| held == id).then_some(())?;
                let clash = super::take_in::code_clash(path, &target_code)?;
                (clash != *path).then_some((path, clash))
            }) {
                return Err(StorageError::state(format!(
                    "the version {} holds {clash:?}, and this working copy tracks {path:?} for a compartment; nothing was changed. Run gos v rm --path {path:?} and commit, which keeps the working file, then move the working file aside",
                    target.hash
                )));
            }
            let (owned_states, states): (Vec<TrackedChange>, Vec<TrackedChange>) =
                states.into_iter().partition(|change| {
                    owned.contains(&change.path) && !converted.contains_key(&change.path)
                });
            // Without a version, update brings each compartment to the tip of its branch,
            // and so does the first update of open (D1 of the compartment addressing
            // amendment). Checkout and a version of the code move the code only, also in
            // open, since an older version of the code may lack a path that a compartment
            // holds and a later version records as code. `--compartment main` moves the
            // code only too.
            // In Gossil alone every move takes each compartment to the paired C of the
            // version (CBR-06).
            let moves = alone
                || (matches!(request.kind, MaterializeKind::Open | MaterializeKind::Update)
                    && name.is_none()
                    && scope == ReadScope::Every)
                || part.is_some();
            let mut shown = if moves {
                tx.compartment_rows(&self.principal, checkout, if alone { super::compartment_branch::Targets::None } else { targets }, limits, &mut work, &mut parse)
                    .await?
            } else {
                Vec::new()
            };
            if moves {
                super::compartment_branch::refuse_git_change(&shown, targets)?;
            }
            // The paired C of the version for each compartment, in Gossil alone.
            if alone {
                for compartment in &mut shown {
                    compartment.tip = tx
                        .paired_c(&compartment.id, (target.rid, &target.hash), i64::MAX, &mut work)
                        .await?
                        .map(|(_, hash)| hash);
                }
            }
            // A compartment that holds a path of the code of the version moves to no C,
            // and the path stays as a working file of the code. Each later move holds it
            // there while the code tracks the path.
            let mut notes = Vec::new();
            let mut from_files = current.files.clone();
            for compartment in &mut shown {
                let paths: Vec<&String> = converted
                    .iter()
                    .filter(|(_, id)| **id == compartment.id)
                    .map(|(path, _)| path)
                    .collect();
                let Some(first) = paths.first() else { continue };
                compartment.tip = None;
                if let Some(commit) = &compartment.shown {
                    from_files.extend(commit.files.iter().filter(|file| paths.contains(&&file.path)).cloned());
                }
                notes.push(format!(
                    "the version holds {first:?} as code, so this working copy now tracks it as code, and the compartment {} stays at no check-in. To end this, run gos v rm --path {first:?} and commit, then delete or move the working file before gos v update takes the notes in; or move to a version whose code lacks it and run gos v update once more",
                    compartment.name
                ));
            }
            from_files.sort_by(|a, b| a.path.cmp(&b.path));
            let behind = match &part {
                None => {
                    tx.behind_tips(&self.principal, &shown, limits, &mut work, &mut parse)
                        .await?
                }
                // `--compartment NAME` moves that compartment to the C that the version
                // names, or to the tip of its branch.
                Some(id) => {
                    shown.retain(|compartment| compartment.id == *id);
                    let compartment = shown.first().ok_or(StorageError::state("update compartment missing"))?;
                    let mut read = super::compartment_read::ReadWork { principal: &self.principal, limits, work: &mut work, parse: &mut parse };
                    let version = super::compartment_read::part_version(&mut tx, command, compartment, name, &mut read).await?;
                    match version {
                        Some(version) if compartment.shown.as_ref().map(|commit| &commit.hash) != Some(&version.hash) => vec![(compartment, version)],
                        _ => Vec::new(),
                    }
                }
            };
            // A version that `--compartment NAME` names is a move that the user asked for,
            // so a C that the working copy cannot show refuses it.
            let explicit = part.is_some() && !matches!(name, None | Some("tip"));
            let root = tx
                .open_tracking_root(checkout, &before.registered_root, &mut work)
                .await?;
            let protected = tx.tracking_protected_paths()?;
            let protected: Vec<&std::path::Path> = protected.iter().map(|p| p.as_path()).collect();
            let guard = tx.tracking_guard(&root)?;
            let pass = capture::Pass::guarded(&root, &protected, &guard)?;
            // A move of one compartment leaves the code, its edits included.
            let plan = if part.is_some() {
                Plan { changes: Vec::new(), steps: Vec::new(), hints: Hints::new() }
            } else {
                build_plan(&pass, &from_files, &target.files, &states, tracking, &unsaved)?
            };
            // The paths of the code before and after the move, which no compartment may
            // write.
            let mut code: BTreeSet<String> =
                rows.keys().filter(|path| !owned.contains(*path)).cloned().collect();
            code.extend(target.files.iter().map(|file| file.path.clone()));
            let command = if request.kind == MaterializeKind::Open { "open" } else { command };
            let mut takes = Vec::new();
            // A compartment whose tip the working copy cannot show stays at its C.
            let mut held = Vec::new();
            for (compartment, tip) in behind {
                if !explicit && let Some(stays) = super::take_in::held_back(compartment, &tip, &code) {
                    held.push(stays);
                    continue;
                }
                takes.push(if part.is_some() {
                    let refusal = |edits: &[String]| format!("{command} --compartment {} refuses: {}", compartment.name, unsaved(edits));
                    super::take_in::plan_move(&pass, compartment, tip, (&owned_states, &code), command, tracking, &refusal)?
                } else if alone {
                    // An unsaved edit of a working file of a compartment follows the rule of
                    // an edit of the code: the move refuses an edit that it changes.
                    let refusal = |edits: &[String]| unsaved(edits);
                    super::take_in::plan_move(&pass, compartment, tip, (&owned_states, &code), command, tracking, &refusal)?
                } else {
                    super::take_in::plan_take_in(&pass, compartment, tip, &owned_states, &code, command, tracking)?
                });
            }
            // A point whose C differs from the C that the working copy shows after the move
            // says so. A compartment that the move holds back keeps the C that it showed.
            if let Some((address, members)) = &point_members {
                for compartment in &shown {
                    let after = match held.iter().find(|stays| stays.compartment == compartment.id) {
                        Some(stays) => stays.from.as_ref(),
                        None => compartment.tip.as_ref(),
                    };
                    let member = members.iter().find(|(id, _)| *id == compartment.id).map(|(_, hash)| hash);
                    if let Some(member) = member && after != Some(member) {
                        notes.push(point_note(address, member, &compartment.name, after.is_some(), false));
                    }
                }
            }
            // A compartment that the move leaves at no C, because the version has no paired
            // C or because its code holds a working file of the compartment, has no C to
            // keep a pending add on. The move refuses each such add by name, before any
            // write, as it refuses an add of the code.
            if converts {
                let no_c: BTreeSet<&String> = takes
                    .iter()
                    .filter(|take| take.tip.hash.is_empty())
                    .map(|take| &take.id)
                    .chain(converted.values())
                    .collect();
                let adds: Vec<String> = owned_states
                    .iter()
                    .filter(|change| owners.get(&change.path).is_some_and(|id| no_c.contains(id)))
                    .filter(|change| {
                        change.state == TrackedState::Added
                            || (change.state == TrackedState::Missing
                                && !shown.iter().any(|compartment| {
                                    compartment.shown.as_ref().is_some_and(|commit| {
                                        commit.files.iter().any(|file| file.path == change.path)
                                    })
                                }))
                    })
                    .map(|change| format!("  ADDED    {}", change.path))
                    .collect();
                if !adds.is_empty() {
                    return Err(StorageError::state(unsaved(&adds)));
                }
            }
            // The code writes a path that the move takes from a compartment.
            for take in &mut takes {
                take.steps.retain(|step| !converted.contains_key(&step.path));
                take.changes.retain(|change| !converted.contains_key(&change.path));
            }
            let take_steps = takes.iter().flat_map(|take| take.steps.iter());
            // When the repository is inside the checkout, a file that the move writes
            // must not take the name of the database or of a sidecar. The writer
            // refuses such a name too, but only after the plan, and a refusal there
            // would block the update.
            super::take_in::refuse_reserved(&pass, plan.steps.iter().chain(take_steps), &|path| {
                format!(
                    "the version holds {path:?}, which is a reserved name of the repository database; nothing was changed"
                )
            })?;
            pass.finish()?;
            let mut steps = plan.steps;
            let mut changes = plan.changes;
            let mut hints = plan.hints;
            for take in &takes {
                steps.extend(take.steps.iter().cloned());
                changes.extend(take.changes.iter().cloned());
                hints.extend(take.hints.clone());
            }
            steps.sort_by(|a, b| a.path.cmp(&b.path));
            changes.sort_by(|a, b| a.path.cmp(&b.path));
            let mut taken: Vec<super::take_in::TakenIn> =
                takes.iter().map(super::take_in::TakeIn::report).collect();
            taken.extend(held);
            taken.sort_by(|a, b| a.compartment.cmp(&b.compartment));
            let modified = changes
                .iter()
                .filter(|change| change.action != FileAction::Unchanged)
                .count();
            // Fossil's checkout refuses an edit, then returns at once at the current
            // version, and writes no missing file.
            let nothing = target.hash == current.hash
                && takes.is_empty()
                && (steps.is_empty() || request.kind == MaterializeKind::Checkout);
            if request.dry_run || nothing {
                return Ok(Planned::Done(UpdateOutcome {
                    from,
                    to,
                    changes,
                    modified,
                    tree,
                    wrote: false,
                    undo: UndoNote::None,
                    taken,
                    notes: notes.clone(),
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
                    let saves: Vec<(&str, &State, &State)> = steps
                        .iter()
                        .map(|step| (step.path.as_str(), &step.before, &step.after))
                        .collect();
                    // The saved state names the C of each compartment that the move
                    // takes to its tip, so that undo shows it again.
                    let heads: Vec<(String, Option<String>)> = takes
                        .iter()
                        .map(|take| (take.id.clone(), take.shown_hash.clone()))
                        .collect();
                    tx.save_update_undo(
                        &self.principal,
                        checkout,
                        current.rid,
                        request.command,
                        &saves,
                        &heads,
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
                (&target, part.is_none()),
                &rows,
                &steps,
                &takes,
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
                &target,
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
                    changes,
                    modified,
                    tree,
                    wrote: true,
                    undo,
                    taken,
                    notes: notes.clone(),
                    view: before,
                },
                hints,
            ))
        }
        .await;
        let result = tx.record(result);
        tx.commit().await?;
        let (mut outcome, hints) = match result? {
            Planned::Done(outcome) => return Ok(outcome),
            Planned::Journal(outcome, hints) => (outcome, hints),
        };
        let planned = planned_name(
            request.version,
            request.compartment,
            outcome.taken.first().map(|taken| taken.to.as_str()),
            &outcome.to.hash,
        );
        *request
            .planned
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(planned);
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

    /// Tell whether stock Fossil made public the private check-in that a working copy is at.
    ///
    /// Open and the reads do not run the rule of the public artifacts, whose cost grows
    /// with the history. They read only one fact of fixed cost. The head is in the
    /// private ledger, as private work that Gossil wrote, and no longer in the table
    /// `private`. A stock `fossil publish` of a private head leaves this state. `gos v
    /// verify` and each write refuse it by name.
    /// # Arguments
    /// * `head` - The hash of the check-in that the working copy is at.
    /// # Returns
    /// True when the head is such a check-in.
    /// # Errors
    /// Refuses SQL failures.
    pub async fn published_private_head(&mut self, head: &str) -> Result<bool, StorageError> {
        let mut tx = self.store.begin_read().await?;
        let rows = tx
            .query_bound(
                "SELECT EXISTS(SELECT 1 FROM blob b JOIN g_private_ledger g ON g.rid=b.rid WHERE b.uuid=?1 AND b.rid NOT IN(SELECT rid FROM private))",
                vec![Value::Text(head.to_owned())],
            )
            .await;
        let rows = tx.record(rows);
        tx.commit().await?;
        Ok(rows? == vec![vec![Value::Integer(1)]])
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

/// The branches of the history, as the transaction of a plan reads them.
pub(super) struct Line {
    /// The walk of the history, with the shared root, the tips and the counters.
    pub(super) walk: super::recorded_history::Walk,
    /// Each version: `trunk` newest first, then the shared root, then each other
    /// branch from its leaf back, then the side versions of stock Fossil.
    pub(super) versions: Vec<LineVersion>,
    /// The index of the version that the working copy is at, its one head.
    pub(super) current: usize,
    /// The index of the tip of `trunk`, which the name `trunk` selects, or of the root
    /// when `trunk` has no check-in.
    pub(super) trunk: usize,
}

impl Line {
    /// Walk the history and read the branches of the working copy.
    /// # Arguments
    /// * `tx` - The plan transaction.
    /// * `principal` - The owner.
    /// * `checkout` - The checkout whose head the versions hold.
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// The versions, with the head of the working copy found among them.
    /// # Errors
    /// Refuses a head that is not a version, and the refusals of the walk.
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
        let trunk = chain(tx, &walk.shared, walk.trunk_tip(), &mut budget, width, work).await?;
        let mut versions = join_trunk(&trunk, &walk.shared);
        // Each branch other than `trunk` follows, from its leaf back to its first
        // check-in. The first one follows a check-in of another branch, which `prev`
        // selects.
        let mut starts = Vec::new();
        // The branch of a compartment holds no version of the code, so no name of
        // update, checkout, cat, diff, revert, tag or branch selects one of its check-ins.
        for tip in walk
            .branch_tips
            .iter()
            .filter(|tip| !super::compartment_branch::reserved(&tip.name))
        {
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
        // Each fork follows, from its leaf back to a version, so that plain `update`
        // moves a working copy on the fork to its leaf, as in Fossil.
        for fork in &walk.forks {
            let first = join_side(tx, &mut versions, fork, width, work).await?;
            for version in &mut versions[first..] {
                version.branch_tip = Some(first);
            }
        }
        for (start, left) in starts {
            // A branch can start from a check-in of a fork, which `trunk` does not hold,
            // or from a public check-in on a reserved name, which a read leaves out. The
            // versions of either join back through first parents.
            let parent = match versions.iter().position(|version| version.hash == left) {
                Some(parent) => parent,
                None => join_side(tx, &mut versions, &left, width, work).await?,
            };
            versions[start].prev = Some(parent);
        }
        // The working copy can be at a check-in of a fork, or at the side of a merge,
        // on no branch. It joins the versions with its first parents, so that plain
        // `update` moves on to the leaf of `trunk`.
        if let Some(hash) = walk.current.clone()
            && !versions.iter().any(|version| version.hash == hash)
        {
            join_side(tx, &mut versions, &hash, width, work).await?;
        }
        let current_hash = walk
            .current
            .clone()
            .unwrap_or_else(|| walk.shared.hash.clone());
        let current = versions
            .iter()
            .position(|version| version.hash == current_hash)
            .ok_or(StorageError::state(
                "recording checkout head is not a check-in of the history",
            ))?;
        Ok(Self {
            walk,
            versions,
            current,
            trunk: 0,
        })
    }

    /// Pick the version that a name selects.
    ///
    /// A keyword or a hash selects as [`select`] does. `tip` selects the newest
    /// check-in, as in Fossil. A branch or tag name selects the newest check-in with
    /// that name, through [`version_name::newest_with_name`].
    /// # Arguments
    /// * `tx` - The transaction of the command.
    /// * `name` - The name, or `None` for the leaf of the branch of the working copy.
    /// * `width` - The ceiling of one value.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The index of the selected version.
    /// # Errors
    /// The refusals of [`select`] and of [`version_name::newest_with_name`], and a name
    /// whose check-in is not a version of the history.
    pub(super) async fn select(
        &self,
        tx: &mut WriteTransaction<'_>,
        name: Option<&str>,
        width: usize,
        work: &mut Budget,
    ) -> Result<usize, StorageError> {
        match select(name, &self.versions, self.current, self.trunk)? {
            Selected::Index(index) => Ok(index),
            Selected::Tip => {
                // Fossil's `tip` is the check-in with the newest date in `event`. A
                // check-in of the branch of a compartment is no version of the code.
                let rows = bounded_rows(
                    tx,
                    "SELECT CAST(b.uuid AS BLOB) FROM event e JOIN blob b ON b.rid=e.objid WHERE e.type='ci' AND NOT EXISTS(SELECT 1 FROM tagxref x WHERE x.rid=e.objid AND x.tagid=8 AND x.tagtype>0 AND x.value GLOB 'gossil-compartment/*') ORDER BY e.mtime DESC LIMIT 1",
                    vec![],
                    1,
                    width,
                    work,
                )
                .await?;
                let hash = one_text(&rows, "update tip")?;
                position(&self.versions, "tip", &hash)
            }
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
                    // A hash of a check-in C of a compartment names its two readers.
                    None => match super::compartment_read::c_named(tx, name, width, work).await? {
                        Some(hash) => Err(StorageError::state(format!(
                            "{name:?} names the check-in C {hash} of a compartment, and no version of the code. To look at its notes, run gos v cat -r {name} --compartment NAME --path PATH; to bring them onto the current path, run gos v revert -r {name} --compartment NAME in a working copy with no Git, or gos v update --compartment NAME {name} over a Git worktree; gos v capture export -r {name} --as NAME --to DIR writes its captured files"
                        ))),
                        None => Err(StorageError::state(error)),
                    },
                }
            }
        }
    }

    /// Read the files of a version.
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

    /// Give the files of a version that a name selects, for `cat` and `diff`.
    ///
    /// No name, or `current`, gives the head of the working copy. Each other name gives
    /// its version.
    /// # Arguments
    /// * `tx` - The transaction.
    /// * `principal` - The owner.
    /// * `name` - The name, or `None` for the head of the working copy.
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
        let index = match name {
            None | Some("current") => self.current,
            Some(name) => {
                self.select(tx, Some(name), limits.parser.input_bytes, work)
                    .await?
            }
        };
        self.version(tx, principal, index, limits, work, parse)
            .await
    }

    /// Pick the version of plain `update`, which never changes the branch of the
    /// working copy: the leaf of its branch.
    /// # Returns
    /// The index of the version.
    pub(super) fn plain_target(&self) -> usize {
        self.versions[self.current].branch_tip.unwrap_or(self.trunk)
    }
}

/// Add the public check-ins of a side, from `hash` back through first parents, until
/// one has a parent that is a version already.
///
/// A side is the leaf of a fork, the public check-in that a branch starts from when
/// the versions lack it, or the check-in that the working copy is at when it is on no
/// branch, such as the side of a merge. A read leaves out a public check-in on a
/// reserved name, so a branch that starts there joins through it.
/// # Arguments
/// * `tx` - The transaction.
/// * `versions` - The versions, which gain the check-ins of the side.
/// * `hash` - The first check-in of the side to add.
/// * `width` - The ceiling of one value.
/// * `work` - The operation ledger.
/// # Returns
/// The index of the version of `hash`.
/// # Errors
/// Refuses a check-in on the way that is private or has no first parent, and SQL
/// failures. The public check-ins of a side do not count against the generation, as in
/// the walk.
async fn join_side(
    tx: &mut WriteTransaction<'_>,
    versions: &mut Vec<LineVersion>,
    hash: &str,
    width: usize,
    work: &mut Budget,
) -> Result<usize, StorageError> {
    const SIDE: &str = "update side version";
    let first = versions.len();
    let mut next = hash.to_owned();
    loop {
        let rows = bounded_rows(
            tx,
            "SELECT b.rid,CAST(c.uuid AS BLOB) FROM blob b JOIN plink p ON p.cid=b.rid AND p.isprim=1 JOIN blob c ON c.rid=p.pid WHERE b.uuid=?1 AND NOT EXISTS(SELECT 1 FROM private v WHERE v.rid=b.rid)",
            vec![Value::Text(next.clone())],
            1,
            width,
            work,
        )
        .await?;
        // A private check-in, or one with no first parent, joins no version.
        let [rid, parent] = columns(exactly_one(&rows, SIDE)?, SIDE)?;
        let parent = text_value(parent, SIDE)?;
        let index = versions.len();
        let prev = versions.iter().position(|version| version.hash == parent);
        versions.push(LineVersion {
            rid: integer_value(rid, SIDE)?,
            hash: next,
            prev: Some(prev.unwrap_or(index + 1)),
            next: index.checked_sub(1).filter(|newer| *newer >= first),
            branch_tip: None,
        });
        if prev.is_some() {
            return Ok(first);
        }
        next = parent;
    }
}

/// Join `trunk` and the root into one list of versions, with the first parent and the
/// next version of each.
/// # Arguments
/// * `trunk` - The check-ins of `trunk`, newest first.
/// * `root` - The shared root.
/// # Returns
/// `trunk`, then the root.
fn join_trunk(trunk: &[(i64, String)], root: &RecordedCommit) -> Vec<LineVersion> {
    let count = trunk.len();
    let mut versions = Vec::with_capacity(count + 1);
    for (index, (rid, hash)) in trunk.iter().enumerate() {
        versions.push(LineVersion {
            rid: *rid,
            hash: hash.clone(),
            prev: Some(index + 1),
            next: index.checked_sub(1),
            branch_tip: None,
        });
    }
    // The next version of the root is the first check-in of `trunk`.
    versions.push(LineVersion {
        rid: root.rid,
        hash: root.hash.clone(),
        prev: None,
        next: count.checked_sub(1),
        branch_tip: None,
    });
    versions
}

/// Read `trunk` from its tip back through the first parent of each check-in, to the
/// root.
/// # Arguments
/// * `tx` - The transaction.
/// * `root` - The shared root.
/// * `tip` - The tip, or `None` before the first check-in of `trunk`.
/// * `budget` - The count of check-ins that the branches may still hold, from the
///   generation.
/// * `width` - The ceiling of one value.
/// * `work` - The operation ledger.
/// # Returns
/// The RID and hash of each check-in, newest first.
/// # Errors
/// Refuses a branch longer than the generation allows, and SQL failures.
async fn chain(
    tx: &mut WriteTransaction<'_>,
    root: &RecordedCommit,
    tip: Option<&RecordedCommit>,
    budget: &mut i64,
    width: usize,
    work: &mut Budget,
) -> Result<Vec<(i64, String)>, StorageError> {
    const PARENT: &str = "update trunk parent";
    let mut line = Vec::new();
    let mut next = tip.map(|tip| (tip.rid, tip.hash.clone()));
    while let Some((rid, hash)) = next {
        line.push((rid, hash));
        let rows = bounded_rows(
            tx,
            "SELECT p.pid,CAST(b.uuid AS BLOB),NOT EXISTS(SELECT 1 FROM private v WHERE v.rid=p.cid) FROM plink p JOIN blob b ON b.rid=p.pid WHERE p.cid=?1 AND p.isprim=1",
            vec![Value::Integer(rid)],
            1,
            width,
            work,
        )
        .await?;
        let [parent, hash, public] = columns(exactly_one(&rows, PARENT)?, PARENT)?;
        // Only the private check-ins count against the generation, as in the walk.
        if *public != Value::Integer(1) {
            *budget -= 1;
        }
        ensure(*budget >= 0, "update branch length")?;
        let parent = integer_value(parent, PARENT)?;
        let hash = text_value(hash, PARENT)?;
        next = (parent != root.rid).then_some((parent, hash));
    }
    Ok(line)
}

/// Read one branch from its leaf back through the first parent of each check-in,
/// until the first check-in of the branch, which has the T card `*branch`.
/// # Arguments
/// * `tx` - The transaction.
/// * `tip` - The RID of the leaf.
/// * `budget` - The count of check-ins that the branches may still hold, from the
///   generation.
/// * `width` - The ceiling of one value.
/// * `work` - The operation ledger.
/// # Returns
/// The RID and hash of each check-in, newest first, and the hash of the check-in that
/// the first one follows.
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
    const PARENT: &str = "update branch parent";
    let mut line = Vec::new();
    let mut next = tip;
    loop {
        let rows = bounded_rows(
            tx,
            "SELECT p.pid,CAST(b.uuid AS BLOB),CAST(c.uuid AS BLOB),EXISTS(SELECT 1 FROM tagxref x WHERE x.rid=p.cid AND x.tagid=8 AND x.srcid=p.cid),NOT EXISTS(SELECT 1 FROM private v WHERE v.rid=p.cid) FROM plink p JOIN blob b ON b.rid=p.pid JOIN blob c ON c.rid=p.cid WHERE p.cid=?1 AND p.isprim=1",
            vec![Value::Integer(next)],
            1,
            width,
            work,
        )
        .await?;
        let [parent, hash, own, start, public] = columns(exactly_one(&rows, PARENT)?, PARENT)?;
        // Only the private check-ins count against the generation, as in the walk.
        if *public != Value::Integer(1) {
            *budget -= 1;
        }
        ensure(*budget >= 0, "update branch length")?;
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

impl WriteTransaction<'_> {
    /// Refuse a version of the code that no working copy can show.
    ///
    /// Such a version holds a working file that `gos v purge` removed, where stock Fossil
    /// stops at `missing content`. With path ceilings, it is also a version whose tree
    /// [`check_target_paths`] refuses. `update` and `fork` run this one rule, so a fork
    /// never writes a branch that no update can open. A check-in C of a compartment with
    /// a purged working file stays fit to show, so a move to it goes on.
    /// # Arguments
    /// * `command` - The command, for the refusal.
    /// * `target` - The version.
    /// * `tracking` - The path ceilings, or `None` when the caller checks the paths
    ///   itself.
    /// # Returns
    /// Success when a working copy can show the version.
    /// # Errors
    /// Refuses a purged working file, and the paths that [`check_target_paths`] refuses.
    pub(super) async fn refuse_unshowable(
        &mut self,
        command: &str,
        target: &RecordedCommit,
        tracking: Option<TrackingLimits>,
    ) -> Result<(), StorageError> {
        for file in &target.files {
            if let Some(at) = self.purge_time(file).await? {
                return Err(StorageError::state(format!(
                    "{command} refuses: the version {} holds {}, which gos v purge removed on {at}, so no working copy can show it; choose another version",
                    target.hash, file.path
                )));
            }
        }
        match tracking {
            Some(tracking) => check_target_paths(target, tracking, FOLDS_CASE),
            None => Ok(()),
        }
    }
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
pub(super) fn check_target_paths(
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
pub(super) struct Plan {
    /// Each path of both trees, in path order.
    pub(super) changes: Vec<FileChange>,
    /// The journal rows.
    pub(super) steps: Vec<Step>,
    /// The facts of each untracked file that the plan adopted.
    pub(super) hints: Hints,
}

/// Build the plan of a move, after the checks for edits and for entries in the way.
/// # Arguments
/// * `pass` - The pass over the checkout.
/// * `current` - The tree that the checkout shows.
/// * `target` - The target tree.
/// * `states` - The state of each tracked path, from status's rule. Each edit among
///   them stops the move.
/// * `tracking` - The path ceilings.
/// * `refusal` - The refusal of the edits, from one line for each.
/// # Returns
/// The plan.
/// # Errors
/// Refuses an edit, an entry in the way and failed system calls,
/// with every path named.
pub(super) fn build_plan(
    pass: &capture::Pass<'_>,
    current: &[RecordedFile],
    target: &[RecordedFile],
    states: &[TrackedChange],
    tracking: TrackingLimits,
    refusal: &dyn Fn(&[String]) -> String,
) -> Result<Plan, StorageError> {
    let current_files: BTreeMap<&str, &RecordedFile> =
        current.iter().map(|f| (f.path.as_str(), f)).collect();
    let target_files: BTreeMap<&str, &RecordedFile> =
        target.iter().map(|f| (f.path.as_str(), f)).collect();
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
    if !edits.is_empty() {
        return Err(StorageError::state(refusal(&edits)));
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

/// Write the journal, the tracked rows, the native checkout keys and the new head, and
/// set the checkout to `recovering`.
/// # Arguments
/// * `tx` - The plan transaction.
/// * `checkout` - The checkout.
/// * `before` - The checkout before the move.
/// * `move_to` - The target version, and whether the move rewrites the rows of
///   the code. A move of one compartment keeps them, and its target is the version of
///   the working copy.
/// * `rows` - The tracked rows before the move.
/// * `steps` - The journal rows.
/// * `takes` - The move of each compartment, to the tip of its branch or to the C that
///   `--compartment NAME VERSION` names.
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
    move_to: (&RecordedCommit, bool),
    rows: &BTreeMap<String, Tracked>,
    steps: &[Step],
    takes: &[super::take_in::TakeIn],
    operation: &str,
    generation: i64,
    pending: i64,
    width: usize,
    work: &mut Budget,
) -> Result<(), StorageError> {
    let (target, code) = move_to;
    let id = || Value::Text(checkout.into());
    write_journal(
        tx,
        checkout,
        &before.head,
        &target.hash,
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
    // Each compartment that the move takes in shows its tip.
    for take in takes {
        tx.take_in_rows(checkout, take, take.tip.rid, &take.tip.hash, work)
            .await?;
    }
    // A move of one compartment keeps every row of the code, edits, adds and removals
    // included, and the version of the working copy.
    if !code {
        return tx.compact_tracking_ids(checkout).await;
    }
    // The move rewrites the rows of the code. The rows of the working files of the
    // compartments stay, and take the numbers after those of the code.
    tx.recording_execute(
        "DELETE FROM g_vfile WHERE checkout_id=?1 AND compartment IS NULL",
        vec![id()],
        work,
    )
    .await?;
    tx.recording_execute(
        "UPDATE g_vfile SET id=-id WHERE checkout_id=?1",
        vec![id()],
        work,
    )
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
    let count = i64::try_from(target.files.len()).map_err(because("update tracked count"))?;
    tx.recording_execute(
        "UPDATE g_vfile SET id=?2+r.n FROM (SELECT id AS old,row_number() OVER (ORDER BY id DESC) AS n FROM g_vfile WHERE checkout_id=?1 AND id<0) AS r WHERE g_vfile.checkout_id=?1 AND g_vfile.id=r.old",
        vec![id(), Value::Integer(count)],
        work,
    )
    .await?;
    tx.set_checkout_version(checkout, target, width, work).await
}

/// Give the pending version after an update.
///
/// An update adds 1 to both counters. A checkout that never had a check-in starts at
/// version 0, and its first update lifts the pending version to two above the new
/// generation, which the `CHECK` of `g_journal` requires. A working copy whose first
/// steps were one add and one commit has a pending version only one above its
/// generation, so an update, revert, undo or redo lifts it.
///
/// The lift came from the add of 0.45.0, which advanced the pending version once
/// for the add and once for the scope of each path. Catalog 11 drops that scope step
/// but keeps the lift and the `CHECK` of `g_journal` that requires it, so a later
/// catalog can lower both together.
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
/// * `old_head` - The head before the move.
/// * `head` - The head after the move.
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
    old_head: &str,
    head: &str,
    steps: &[Step],
    operation: &str,
    counters: (i64, i64),
    work: &mut Budget,
) -> Result<(), StorageError> {
    let (generation, pending) = counters;
    let id = || Value::Text(checkout.into());
    // The one head of the working copy after the move.
    let after = Value::Text(head.into());
    tx.recording_execute(
        "INSERT INTO g_journal(checkout_id,operation_id,expected_generation,expected_pending_version,resulting_pending_version,resulting_generation,old_head,new_head,state) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,'pending')",
        vec![id(), Value::Text(operation.into()), Value::Integer(generation), Value::Integer(pending), Value::Integer(next_pending(generation, pending)), Value::Integer(generation + 1), Value::Text(old_head.into()), after.clone()],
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
            "UPDATE g_checkout SET head=?1,generation=?2,pending_version=?3,availability='recovering' WHERE checkout_id=?4 AND generation=?5 AND pending_version=?6 AND availability='ready'",
            vec![after, Value::Integer(generation + 1), Value::Integer(next_pending(generation, pending)), id(), Value::Integer(generation), Value::Integer(pending)],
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

    /// Give `trunk` with three check-ins, then the root.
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

    /// A retry after the plan names the point again, the C of a move of one compartment,
    /// or the version of the code.
    #[test]
    fn a_retry_names_the_planned_version() {
        let point = Some("point:abcdef0123");
        assert_eq!(
            planned_name(point, None, Some("c1"), "s1"),
            "point:abcdef0123"
        );
        assert_eq!(
            planned_name(point, Some("agent"), Some("c1"), "s1"),
            "point:abcdef0123"
        );
        assert_eq!(
            planned_name(Some("next"), Some("agent"), Some("c1"), "s1"),
            "c1"
        );
        assert_eq!(
            planned_name(Some("next"), Some("agent"), None, "s1"),
            "current"
        );
        assert_eq!(
            planned_name(Some("next"), Some("main"), Some("c1"), "s1"),
            "s1"
        );
        assert_eq!(planned_name(None, None, None, "s1"), "s1");
    }

    /// A point selects no version of the code, and a move to a point takes one member.
    #[test]
    fn a_point_moves_one_compartment_only() {
        let error = select(Some("point:abcdef0123"), &line(), 2, 0).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("names a point, which only update, checkout, cat, diff and fork take"),
            "{error}"
        );
        let member = |id: &str, name: &str| crate::storage::repository::change_at::PointCheckin {
            compartment: id.into(),
            name: name.into(),
            hash: format!("{id}hash"),
        };
        let mut point = PointVersion {
            address: "point:abcdef0123".into(),
            oid: Some("09a6".into()),
            checkins: vec![member("a", "agent")],
            code: Vec::new(),
        };
        let one = |id: &str, name: &str| ReadScope::One {
            id: id.into(),
            name: name.into(),
        };
        assert_eq!(
            point_member("update", ReadScope::Every, &point).unwrap(),
            (one("a", "agent"), "ahash".into())
        );
        assert_eq!(
            point_member("update", one("a", "agent"), &point).unwrap(),
            (one("a", "agent"), "ahash".into())
        );
        let error = point_member("update", ReadScope::Code, &point).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("its code is the Git commit 09a6"),
            "{error}"
        );
        let error = point_member("checkout", one("b", "notes"), &point).unwrap_err();
        assert!(
            error.to_string().ends_with(
                "the point names no check-in of the compartment notes. It names a check-in of: agent; nothing was changed"
            ),
            "{error}"
        );
        point.checkins.push(member("b", "notes"));
        let error = point_member("update", ReadScope::Every, &point).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("each of agent, notes; give --compartment NAME"),
            "{error}"
        );
        point.checkins.clear();
        point.oid = None;
        let error = point_member("update", ReadScope::Every, &point).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("names no check-in of a compartment and none of the code")
                && error
                    .to_string()
                    .contains("the point names no version of the code"),
            "{error}"
        );
        // One check-in of the code, as a point of `gos v commit` names, moves the code with
        // no option and with `--compartment main`.
        point.code.push("codehash".into());
        for scope in [ReadScope::Every, ReadScope::Code] {
            assert_eq!(
                point_member("update", scope, &point).unwrap(),
                (ReadScope::Code, "codehash".into())
            );
        }
        point.checkins.push(member("a", "agent"));
        let error = point_member("update", ReadScope::Every, &point).unwrap_err();
        assert!(
            error.to_string().contains(
                "a check-in of the code and of each of agent; give --compartment NAME to move one of them, main for the code"
            ),
            "{error}"
        );
        point.checkins.clear();
        point.code.clear();
        assert_eq!(point.names(), "none");
        // Two check-ins of one compartment name no one version of it, and a check-in of the
        // code is named in the refusal of main.
        point.checkins = vec![member("a", "agent"), member("a", "agent")];
        point.checkins[1].hash = "otherhash".into();
        let error = point_member("update", one("a", "agent"), &point).unwrap_err();
        assert!(
            error.to_string().contains(
                "names 2 check-ins of the compartment agent, so it names no one version of it; give -r HASH with one of: ahash, otherhash; nothing was changed"
            ),
            "{error}"
        );
        point.code = vec!["codehash".into(), "otherhash".into()];
        let error = point_member("update", ReadScope::Code, &point).unwrap_err();
        assert!(
            error.to_string().contains(
                "the point names two or more check-ins of the code, so it gives no one version of the code; it names the check-in codehash of the code, which -r codehash reads; it names the check-in otherhash of the code"
            ),
            "{error}"
        );
    }

    /// A refusal of an edit lists the edit lines, then the way out.
    #[test]
    fn unsaved_lists_edits_then_the_way_out() {
        let edits = ["  EDITED   a.txt".to_owned(), "  MISSING  b.txt".to_owned()];
        assert_eq!(
            unsaved(&edits),
            format!(
                "there are unsaved changes in the current check-out:\n  EDITED   a.txt\n  MISSING  b.txt\n{EDITS}"
            )
        );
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
        // Plain update stays on `trunk`, at its tip. The newest check-in, `tip`, waits
        // for its lookup.
        assert_eq!(at(None, 2, 0), Some(0));
        assert_eq!(select(Some("tip"), &line, 2, 0).unwrap(), Selected::Tip);
        assert_eq!(select(Some("latest"), &line, 2, 0).unwrap(), Selected::Tip);
        assert_eq!(at(Some("current"), 2, 3), Some(2));
        assert_eq!(at(Some("prev"), 2, 3), Some(3));
        assert_eq!(at(Some("previous"), 0, 3), Some(1));
        assert_eq!(at(Some("next"), 2, 3), Some(1));
        assert_eq!(at(Some("F000"), 0, 3), Some(2));
        assert_eq!(at(Some(&"0000".repeat(16)), 0, 3), Some(3));
        assert!(refusal("prev", 3).contains("no previous"));
        assert!(refusal("next", 0).contains("no next"));
        // trunk names the index that the caller gives as the tip of `trunk`.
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
                    error: format!("no version of the history matches {name:?}. {NAMES}"),
                }
            );
            assert!(NAMES.contains("tip, latest, trunk"));
        }
        // A check-in that a name selects must be a version of the history.
        assert_eq!(position(&line, "v1", &line[2].hash).unwrap(), 2);
        let error = position(&line, "v1", "ffff").unwrap_err().operation;
        assert_eq!(
            error,
            "the name \"v1\" selects check-in ffff, which is not on a branch of the history"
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
