//! Read and check the branch of each private compartment, and the working files of each
//! compartment in a working copy.
//!
//! A private compartment records its working files on the private branch
//! `gossil-compartment/ID`, where ID is its registry ID (point 6 of the compartment
//! addressing amendment). Each check-in C of that branch is a W, a check-in of a private
//! branch. The first C follows the shared root and cancels `trunk`. Each later C follows
//! the C before it. All working copies share the branch.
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

/// Give the name of the branch of a compartment.
/// # Arguments
/// * `id` - The registry ID of the compartment.
/// # Returns
/// `gossil-compartment/ID`.
pub(super) fn branch_name(id: &str) -> String {
    format!("{PREFIX}{id}")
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

/// Give the working part of a check-in C: its files less the captured paths.
///
/// A working copy shows the working files of a C, and never a captured path. So each
/// command that maps a C to the rows of a working copy, writes its working files, or
/// checks a working copy against it reads this part only.
/// # Arguments
/// * `commit` - The check-in.
/// # Returns
/// The check-in with its captured paths left out.
pub(super) fn working_part(mut commit: RecordedCommit) -> RecordedCommit {
    commit.files.retain(|file| !captured(&file.path));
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
    /// The hash of the open leaf of the branch of the compartment, or `None` before its
    /// first C.
    pub(super) tip: Option<String>,
    /// The captured paths of the C that the working copy shows, which `shown` leaves
    /// out, in path order.
    pub(super) captured: Vec<RecordedFile>,
}

/// Give the tree of a new C from the tree of its working files and its parent C: the
/// working files, with each captured path of the parent as it is there.
///
/// A commit records the working files of a compartment and never a captured path, and a
/// capture records captured paths and never a working file. So each new C keeps what the
/// other kind of write recorded, and no write drops a captured path.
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
    /// Give the whole C that the working copy shows, its captured paths included, for a
    /// read of its files.
    /// # Returns
    /// The C, or `None` before the working copy shows one.
    pub(super) fn whole(&self) -> Option<RecordedCommit> {
        self.shown.as_ref().map(|commit| {
            let mut commit = commit.clone();
            commit.files.extend(self.captured.iter().cloned());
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
    /// and a row without one is a pending add. Each working file of that C has a row. No
    /// working copy shows a C whose working file a purge removed.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `checkout` - The working copy.
    /// * `limits` - The content and parser ceilings.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// Each native compartment, in the order of its registry ID, with the C that the
    /// working copy shows and the tip of its branch.
    /// # Errors
    /// Refuses each row that differs from these rules, a C that the proof refuses, a C
    /// with a purged working file, and the refusals of the reads.
    pub(super) async fn validate_compartment_rows(
        &mut self,
        principal: &Principal,
        checkout: &str,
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
        let mut shown = Vec::new();
        for (id, name, _) in &natives {
            let branch = branch_name(id);
            // The branch of a compartment has at most one leaf, an open private C.
            let leaves = bounded_rows(
                self,
                LEAVES,
                vec![Value::Text(branch.clone())],
                2,
                width,
                work,
            )
            .await?;
            let tip = branch_tip(&branch, name, &leaves)?;
            // A C on the branch makes a leaf of it, so a working copy that shows one shows
            // a branch with a tip.
            let mut captured = Vec::new();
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
                    if self.checkin_branch(rid, width, work).await?.as_deref()
                        != Some(branch.as_str())
                    {
                        return Err(StorageError::state(format!(
                            "the working copy {checkout} shows the check-in {head} as one of the compartment {name}, but it is not on the branch {branch}"
                        )));
                    }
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
                    let commit = working_part(whole);
                    // Rule 5 of the proof of a purged history: no working copy shows a
                    // check-in whose working file a purge removed. A captured path is no
                    // working file, so a purge of one leaves the C fit to show.
                    if let Some(file) = commit.files.iter().find(|file| file.rid == 0) {
                        return Err(StorageError::state(super::purge::shown_tombstone(
                            checkout,
                            &commit.hash,
                            &file.path,
                        )));
                    }
                    Some(commit)
                }
            };
            shown.push(ShownCompartment {
                id: id.clone(),
                name: name.clone(),
                shown: commit,
                tip,
                captured,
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

    /// Give the path of each working file of each check-in C of the branch of a
    /// compartment, less the captured paths, so that an edit of its patterns cannot free a path that `update` or
    /// `checkout` of an older C would write again.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `id` - The registry ID of the compartment.
    /// * `limits` - The content and parser ceilings.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// The paths, each once, in byte order, or none before the first C of the branch.
    /// # Errors
    /// Gives the refusals of the reads.
    pub(super) async fn branch_paths(
        &mut self,
        principal: &Principal,
        id: &str,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<std::collections::BTreeSet<String>, StorageError> {
        let rows = bounded_rows(
            self,
            "SELECT b.uuid FROM tagxref x JOIN blob b ON b.rid=x.rid WHERE x.tagid=8 AND x.tagtype>0 AND x.value=?1 ORDER BY b.rid",
            vec![Value::Text(branch_name(id))],
            limits.parser.entries,
            limits.parser.input_bytes,
            work,
        )
        .await?;
        let mut paths = std::collections::BTreeSet::new();
        for row in &rows {
            let hash = text_cell(row)?;
            let commit = self
                .recorded_version(principal, &hash, limits, work, parse)
                .await?;
            // A captured path is no working file, and no pattern claims it.
            paths.extend(working_part(commit).files.into_iter().map(|file| file.path));
        }
        Ok(paths)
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
