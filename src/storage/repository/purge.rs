//! Remove every version of one path from the private commits, for `gos v purge`.
//!
//! A purge keeps each commit and its hash, and removes the bytes of the path, as slice
//! 1 of the purge amendment of the specification says. It takes the private commits of
//! one part of the history, or of each part that `--compartment` names. A part is the
//! code or one native compartment, whose check-ins C are on the branch
//! `gossil-compartment/ID` beside Git, or on each branch `gossil-compartment/ID/NAME` in
//! Gossil alone. So the purge of a path of a compartment takes it from every branch of
//! that compartment.
//!
//! The section "Purge" of the compartment branches amendment changes two rules for a
//! compartment. A working copy may show a C whose working file a purge removed, so a move
//! to old code goes on. And the purge refuses a working copy only when it tracks a removed
//! version of the path, or has a pending add of it, and never for the tip of a branch of a
//! compartment. The purge still refuses when the tip of a branch of the code holds the
//! path.
//!
//! [`LocalOwnerRepository::purge_files`] works in one write transaction with
//! `PRAGMA secure_delete=ON`. It stores in full each kept artifact whose delta source it
//! removes, and deletes each removed blob and its rows. It sets `fid` and `pid` to 0 in
//! each `mlink` row that named one, as a stock `fossil rebuild` of a shunned hash does,
//! and writes one row of `shun` and one of `g_purged` for each hash. It clears each saved
//! undo state that holds a removed version or names a commit that the purge takes, and
//! writes the config row [`UNWIPED`]. After the commit,
//! [`LocalOwnerRepository::finish_purge`] runs `VACUUM` and empties the WAL, and then
//! deletes the row.
//!
//! [`WriteTransaction::prove_purges`] holds rules 1, 2 and 5 of the proof of a purged
//! history. Rules 3, 4 and 6 are in the walk of `recorded_history.rs`, through
//! `file_identity`, and in `expected_links` of `history_proof.rs`. `gos v verify`
//! checks rule 7.
//!
//! ## Recommendations
//! Keep each rule of a purged history in this one function, which the full proof and
//! each write run. The purge deletes the row of the private ledger of each artifact
//! that it removes, because rule 7 of `EXPOSED_ARTIFACT` in `recorded_history.rs`
//! refuses a ledger row that names no artifact.
use super::recorded_history::{RecordedCommit, bounded_rows, bounded_scalar};
use super::tracking::{TrackingLimits, capture};
use super::{AdmissionLimits, LocalOwnerRepository, StorageError, Value};
use crate::storage::{WriteTransaction, content::Budget, policy::Principal};
use std::collections::{BTreeMap, BTreeSet};

/// The config row that a purge writes in its transaction, and deletes when the wipe of
/// the free pages and of the WAL succeeds.
pub(crate) const UNWIPED: &str = "gossil-purge-unwiped";

/// Write the row [`UNWIPED`], with its name as `?1`.
///
/// The value is the time and 16 random bytes in hex, so each write of the row gives it
/// a new value. A wipe deletes the row only when the row still holds the value that it
/// read before the wipe, so it never deletes the row of a purge that committed during
/// the wipe.
pub(crate) const MARK_UNWIPED: &str = "INSERT OR REPLACE INTO config(name,value,mtime) VALUES(?1,strftime('%Y-%m-%d %H:%M:%S','now')||' '||lower(hex(randomblob(16))),unixepoch())";

/// The comment of each `shun` row that a purge writes. It names no path, because a
/// stock clone copies the row and a path name can itself be the secret. The path stays
/// only in `g_purged`.
const SHUN_COMMENT: &str = "gossil purge";

/// The most rows of one list that a purge reads.
const ROWS: usize = 1 << 24;

/// The selection of one purge.
#[derive(Clone, Copy, Debug)]
pub struct PurgeRequest<'a> {
    /// Each exact path, relative to the root of the working copy.
    pub paths: &'a [&'a str],
    /// The commits that the purge takes.
    pub scope: PurgeScope<'a>,
    /// True to remove the bytes, false to print the plan and change nothing.
    pub apply: bool,
}

/// The commits that one purge takes, as the options of `gos v purge files` give them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PurgeScope<'a> {
    /// The one part whose private commits name each path.
    Alone,
    /// The one private branch of the code with this name.
    Branch(&'a str),
    /// The name of each part, `main` for the code or the name of a native compartment.
    Parts(&'a [&'a str]),
}

/// One part of the history, which is the code, as `None`, or the registry ID of one native
/// compartment, whose check-ins C are on the branches `gossil-compartment/ID` and
/// `gossil-compartment/ID/NAME`.
type Part = Option<String>;

/// The commits that one purge selects.
#[derive(Clone, Debug)]
enum Selection {
    /// The private commits of the one part whose commits name each path.
    Alone,
    /// The private commits of one branch of the code.
    Branch(String),
    /// The private commits of each named part.
    Parts(BTreeSet<Part>),
}

/// The check that no working copy shows a path that a purge removes.
struct ShownCheck {
    /// The path.
    path: String,
    /// The hash of each selected commit that names the path.
    chosen: BTreeSet<String>,
    /// The parts that the purge selects for the path.
    parts: BTreeSet<Part>,
}

/// The result of [`WriteTransaction::plan_purge`], with the versions to remove, the plan
/// of each path and the checks of the working copies.
type Planned = (Removed, Vec<PurgePlan>, Vec<ShownCheck>);

/// What a purge of one path removes, or would remove.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PurgePlan {
    /// The path.
    pub path: String,
    /// The hash of each version of the path that the purge removes, in RID order.
    pub hashes: Vec<String>,
    /// The hash of each private commit that names the path and keeps its hash, oldest
    /// first.
    pub commits: Vec<String>,
    /// The hash of the empty version of the path, when a selected commit holds one.
    /// The purge keeps it, because it holds no byte and every empty file shares it.
    pub empty: Option<String>,
    /// The name of each compartment whose check-ins the purge takes the path from, in
    /// name order. Empty when it takes the path from the code only.
    pub compartments: Vec<String>,
    /// True when the purge takes the path from a private commit of the code.
    pub code: bool,
}

/// What a purge did, or would do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PurgeOutcome {
    /// The plan of each path, in the order of the request.
    pub plans: Vec<PurgePlan>,
}

/// The versions that one purge removes, as the RID of each hash and each path of the
/// selection that holds it.
type Removed = BTreeMap<String, (i64, BTreeSet<String>)>;

/// Say whether a hash names the empty artifact, which no purge removes.
/// # Arguments
/// * `hash` - A full hash.
/// # Returns
/// True for the SHA1 or the SHA3-256 hash of zero bytes.
fn empty_hash(hash: &str) -> bool {
    hash == hash_like(b"", hash)
}

/// One row of the record of the purges.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PurgedEntry {
    /// The hash of the removed version.
    pub hash: String,
    /// The path of the version.
    pub path: String,
    /// The time of the purge, in UTC, as `YYYY-MM-DD HH:MM:SS`.
    pub purged_at: String,
}

/// One check-in that the purge read.
struct Checkin {
    /// Its identity and files.
    commit: RecordedCommit,
    /// True for a private check-in.
    private: bool,
    /// The value of its `branch` tag.
    branch: String,
    /// True when the check-in is a leaf.
    leaf: bool,
    /// The part of the check-in.
    part: Part,
}

/// Give the part of a check-in by its branch.
/// # Arguments
/// * `branch` - The value of its `branch` tag.
/// # Returns
/// The registry ID of the compartment of a branch `gossil-compartment/ID` or
/// `gossil-compartment/ID/NAME`, or `None` for a branch of the code.
fn part_of(branch: &str) -> Part {
    super::compartment_branch::compartment_id(branch).map(str::to_owned)
}

/// Name one part in a message.
/// # Arguments
/// * `part` - The part.
/// * `names` - The name of each native compartment, by registry ID.
/// # Returns
/// `the code`, or `the compartment NAME`.
fn part_label(part: &Part, names: &BTreeMap<String, String>) -> String {
    match part {
        None => "the code".to_owned(),
        Some(id) => format!(
            "the compartment {}",
            names.get(id).map_or(id.as_str(), String::as_str)
        ),
    }
}

/// Give the value of `--compartment` that names one part.
/// # Arguments
/// * `part` - The part.
/// * `names` - The name of each native compartment, by registry ID.
/// # Returns
/// `main`, or the name of the compartment.
fn part_option(part: &Part, names: &BTreeMap<String, String>) -> String {
    match part {
        None => "main".to_owned(),
        Some(id) => names.get(id).cloned().unwrap_or_else(|| id.clone()),
    }
}

/// Name several parts in a message, joined by `and`.
/// # Arguments
/// * `parts` - The parts.
/// * `names` - The name of each native compartment, by registry ID.
/// # Returns
/// The text, such as `the code and the compartment agent`.
fn parts_label(parts: &BTreeSet<Part>, names: &BTreeMap<String, String>) -> String {
    parts
        .iter()
        .map(|part| part_label(part, names))
        .collect::<Vec<_>>()
        .join(" and ")
}

/// Give the refusal of an F card whose file has no row and no purge of the same path.
/// # Arguments
/// * `hash` - The hash of the file.
/// * `path` - The path of the F card.
/// # Returns
/// The refusal, which names the hash and the path.
pub(super) fn missing_artifact(hash: &str, path: &str) -> String {
    format!(
        "recording file unavailable: the artifact {hash} of {path} is missing, and no gos v purge of {path} removed it. A stock command such as fossil purge or fossil test-content-erase removes an artifact; restore a backup with gos v backup --repository REPO --restore BACKUP"
    )
}

/// Give the refusal of a public check-in that names a purged hash (rule 6).
/// # Arguments
/// * `commit` - The hash of the public check-in.
/// * `path` - The path of the file.
/// * `hash` - The purged hash.
/// # Returns
/// The refusal.
pub(super) fn public_tombstone(commit: &str, path: &str, hash: &str) -> String {
    format!(
        "the public check-in {commit} names {path} at {hash}, which gos v purge removed; no public check-in may name a purged hash. Restore a backup with gos v backup --repository REPO --restore BACKUP"
    )
}

/// Give the words that name the purge of a file, for each command that would read or
/// write its bytes (the rule of `WriteTransaction::purge_time`).
/// # Arguments
/// * `path` - The path, as the command shows it.
/// * `at` - The time of the purge.
/// # Returns
/// `PATH: purged on DATE`.
pub(super) fn purged_line(path: &str, at: &str) -> String {
    format!("{path}: purged on {at}")
}

/// Give the refusal of a working copy whose version of the code holds a file that a purge
/// removed (rule 5). A working copy may show a C with such a working file.
/// # Arguments
/// * `checkout` - The ID of the working copy.
/// * `commit` - The hash of the version that it shows.
/// * `path` - The purged path.
/// # Returns
/// The refusal.
pub(super) fn shown_tombstone(checkout: &str, commit: &str, path: &str) -> String {
    format!(
        "the working copy {checkout} shows the version {commit}, whose file {path} gos v purge removed; restore a backup with gos v backup --repository REPO --restore BACKUP"
    )
}

/// Decode one text cell.
/// # Arguments
/// * `value` - The cell.
/// * `what` - The name of the cell, for the refusal.
/// # Returns
/// The text.
/// # Errors
/// Refuses a cell that is not text.
fn text(value: &Value, what: &str) -> Result<String, StorageError> {
    match value {
        Value::Text(text) => Ok(text.clone()),
        _ => Err(StorageError::state(format!("purge: {what} is not text"))),
    }
}

/// Give the cells of one row of a known width.
/// # Arguments
/// * `row` - The row.
/// * `what` - The refusal of a row of another width.
/// # Returns
/// The cells.
/// # Errors
/// Refuses a row of another width.
fn columns<'a, const N: usize>(
    row: &'a [Value],
    what: &'static str,
) -> Result<&'a [Value; N], StorageError> {
    <&[Value; N]>::try_from(row).map_err(|_| StorageError::state(what))
}

/// Give a cell as text for a refusal, and any other value in its debug form.
/// # Arguments
/// * `value` - The cell.
/// # Returns
/// The text.
fn cell_text(value: &Value) -> String {
    match value {
        Value::Text(text) => text.clone(),
        other => format!("{other:?}"),
    }
}

/// Read the paths and the time of the purge of one hash, from the one row of the
/// aggregate query of [`WriteTransaction::purged_on`].
/// # Arguments
/// * `rows` - The rows of the query.
/// # Returns
/// The paths and the time, or `None` when no purge removed the hash.
/// # Errors
/// Refuses rows of another shape.
fn purged_row(rows: &[Vec<Value>]) -> Result<Option<(String, String)>, StorageError> {
    match rows {
        [row] => match row.as_slice() {
            [Value::Null, Value::Null] => Ok(None),
            [Value::Text(path), Value::Text(at)] => Ok(Some((path.clone(), at.clone()))),
            _ => Err(StorageError::state("g_purged row invalid")),
        },
        _ => Err(StorageError::state("g_purged rows invalid")),
    }
}

/// Refuse a purge that leaves a kept artifact as a delta of a removed one.
/// # Arguments
/// * `left` - The deltas whose source is the removed artifact.
/// * `own` - Those of them that the purge removes too.
/// # Returns
/// Success when the purge removes each such delta.
/// # Errors
/// Refuses a kept delta, which `undelta` left because its full form is over the
/// ceiling of one artifact.
fn refuse_kept_delta(left: i64, own: i64) -> Result<(), StorageError> {
    if left == own {
        Ok(())
    } else {
        Err(StorageError::state(
            "purge refuses: a kept artifact is too large to store in full, so it stays a delta of a removed version",
        ))
    }
}

/// Decode one integer cell.
/// # Arguments
/// * `value` - The cell.
/// * `what` - The name of the cell, for the refusal.
/// # Returns
/// The integer.
/// # Errors
/// Refuses a cell that is not an integer.
fn integer(value: &Value, what: &str) -> Result<i64, StorageError> {
    match value {
        Value::Integer(value) => Ok(*value),
        _ => Err(StorageError::state(format!(
            "purge: {what} is not an integer"
        ))),
    }
}

/// Give the hash of bytes in the form of a purged hash.
/// # Arguments
/// * `bytes` - The bytes.
/// * `like` - A hash whose length selects SHA1 or SHA3-256.
/// # Returns
/// The lowercase hash.
fn hash_like(bytes: &[u8], like: &str) -> String {
    if like.len() == 40 {
        crate::content_hash::hex(&crate::content_hash::sha1(bytes))
    } else {
        crate::content_hash::sha3(bytes, 256)
            .map(|digest| crate::content_hash::hex(&digest))
            .unwrap_or_default()
    }
}

impl WriteTransaction<'_> {
    /// Prove the record of each purge by rules 1, 2 and 5 of the proof of a purged
    /// history.
    ///
    /// 1. Each `g_purged` row names a hash with no row in `blob` and a row in `shun`.
    /// 2. Each `shun` row has a `g_purged` row, so a shun of the stock page `/shun` is
    ///    refused.
    /// 5. No row of `g_vfile`, `g_undo_vfile`, `g_file_undo`, `g_journal_file` or
    ///    `g_stashfile` names a purged hash.
    ///
    /// The full proof and each write run it, in place of the old checks that kept
    /// `g_purged` and `shun` empty.
    /// # Returns
    /// Success when each rule holds.
    /// # Errors
    /// Refuses the first rule that fails, naming the hash, and SQL failures.
    pub(super) async fn prove_purges(&mut self) -> Result<(), StorageError> {
        /// Each check: the query that finds the first hash that breaks a rule, and the
        /// refusal, which names it.
        const RULES: &[(&str, &str)] = &[
            (
                "SELECT artifact_hash FROM g_purged p WHERE EXISTS(SELECT 1 FROM blob b WHERE b.uuid=p.artifact_hash) LIMIT 1",
                "the purged artifact {} has a row in blob again; a purge removes it, and Gossil does not store it again",
            ),
            (
                "SELECT artifact_hash FROM g_purged p WHERE NOT EXISTS(SELECT 1 FROM shun s WHERE s.uuid=p.artifact_hash) LIMIT 1",
                "the purged artifact {} has no row in shun, which gos v purge writes beside the row of g_purged",
            ),
            (
                "SELECT CAST(uuid AS TEXT) FROM shun s WHERE NOT EXISTS(SELECT 1 FROM g_purged p WHERE p.artifact_hash=s.uuid) LIMIT 1",
                "the shun row of {} has no row in g_purged, so gos v purge did not write it; a shun of the stock page /shun is refused. Restore a backup with gos v backup --repository REPO --restore BACKUP",
            ),
            (
                "SELECT mhash FROM g_vfile WHERE mhash IN (SELECT artifact_hash FROM g_purged) UNION ALL SELECT mhash FROM g_undo_vfile WHERE mhash IN (SELECT artifact_hash FROM g_purged) UNION ALL SELECT before_hash FROM g_journal_file WHERE before_hash IN (SELECT artifact_hash FROM g_purged) UNION ALL SELECT after_hash FROM g_journal_file WHERE after_hash IN (SELECT artifact_hash FROM g_purged) UNION ALL SELECT hash FROM g_stashfile WHERE hash IN (SELECT artifact_hash FROM g_purged) LIMIT 1",
                "the state of a working copy names the purged artifact {}",
            ),
            (
                "SELECT pathname||' at the RID '||rid FROM g_vfile WHERE typeof(rid)='integer' AND rid>0 AND NOT EXISTS(SELECT 1 FROM blob b WHERE b.rid=g_vfile.rid) UNION ALL SELECT pathname||' at the RID '||rid FROM g_undo_vfile WHERE typeof(rid)='integer' AND rid>0 AND NOT EXISTS(SELECT 1 FROM blob b WHERE b.rid=g_undo_vfile.rid) LIMIT 1",
                "the state of a working copy names the file {}, which has no row in blob; a stock command such as fossil purge removes an artifact. Restore a backup with gos v backup --repository REPO --restore BACKUP",
            ),
        ];
        for &(sql, refusal) in RULES {
            if let Some(row) = self.query_bound(sql, vec![]).await?.first() {
                let name = row.first().map_or_else(String::new, cell_text);
                return Err(StorageError::state(refusal.replacen("{}", &name, 1)));
            }
        }
        // `g_file_undo` holds bytes and no hash, so each saved row is hashed, whatever
        // its path.
        if let Some((checkout, path, hash)) = self.purged_undo_rows().await?.into_iter().next() {
            return Err(StorageError::state(format!(
                "the saved undo state of the working copy {checkout} holds, at {path}, the bytes of the purged artifact {hash}"
            )));
        }
        Ok(())
    }

    /// Find each saved row of `g_file_undo` whose bytes are those of a purged hash.
    ///
    /// It is the one rule of the saved undo state. No row, of any path and either
    /// direction, holds purged bytes. The purge clears the state of each working copy
    /// that it gives, and the proof refuses any. Each writer of a row refuses such
    /// bytes first, through [`Self::refuse_purged_bytes`].
    /// # Returns
    /// The working copy, the path and the purged hash of each such row. A SQLite file with
    /// no purge record reads no row.
    /// # Errors
    /// Refuses SQL failures.
    pub(super) async fn purged_undo_rows(
        &mut self,
    ) -> Result<Vec<(String, String, String)>, StorageError> {
        if !self.any_purge().await? {
            return Ok(Vec::new());
        }
        let rows = self
            .query_bound(
                "SELECT checkout_id,pathname,content FROM g_file_undo WHERE typeof(content)='blob' ORDER BY checkout_id,pathname",
                vec![],
            )
            .await?;
        let mut found = Vec::new();
        for row in rows {
            if let [Value::Text(checkout), Value::Text(path), Value::Blob(bytes)] = row.as_slice()
                && let Some(hash) = self.purged_hash_of(bytes).await?
            {
                found.push((checkout.clone(), path.clone(), hash));
            }
        }
        Ok(found)
    }

    /// Say whether the SQLite file holds a purge record.
    /// # Returns
    /// True when `g_purged` has a row.
    /// # Errors
    /// Refuses SQL failures.
    async fn any_purge(&mut self) -> Result<bool, StorageError> {
        Ok(self
            .query_bound("SELECT EXISTS(SELECT 1 FROM g_purged)", vec![])
            .await?
            != vec![vec![Value::Integer(0)]])
    }

    /// Give the purged hash of some bytes, by SHA1 or by SHA3-256.
    /// # Arguments
    /// * `bytes` - The bytes.
    /// # Returns
    /// The purged hash, or `None` when no purge removed the bytes.
    /// # Errors
    /// Refuses SQL failures.
    async fn purged_hash_of(&mut self, bytes: &[u8]) -> Result<Option<String>, StorageError> {
        for like in [&"0".repeat(40), &"0".repeat(64)] {
            let hash = hash_like(bytes, like);
            if self.purged_on(&hash).await?.is_some() {
                return Ok(Some(hash));
            }
        }
        Ok(None)
    }

    /// Give the time of the purge of one file of a version, by the one rule of a purged
    /// working file.
    ///
    /// A file whose bytes `gos v purge` removed has RID 0. Each command treats it by one
    /// rule. The version still holds the path, so a list of the paths of the version
    /// counts it, as point p of `gos v compartment edit` does, and its refusal names the
    /// purge. A command that reads or writes its bytes names the purge and writes no byte
    /// of it. `cat`, `diff`, `revert -r --path` and the `KEPT` line of `revert -r` name it
    /// with [`purged_line`], and `capture export`, `change show --at` and `update` name it
    /// in their own words. `status` names it only when it prints no row
    /// of the working copy for the path. A check-in C of a compartment with such a file
    /// stays a version that a working copy may show and that a point may name. A version
    /// of the code with such a file does not (rule 5), as `refuse_unshowable` of
    /// `update.rs` checks.
    /// # Arguments
    /// * `file` - A file of a version.
    /// # Returns
    /// The time of the purge, empty when `g_purged` lacks the hash, or `None` when the
    /// SQLite file holds the bytes.
    /// # Errors
    /// Refuses SQL failures.
    pub(super) async fn purge_time(
        &mut self,
        file: &super::recorded_history::RecordedFile,
    ) -> Result<Option<String>, StorageError> {
        if file.rid != 0 {
            return Ok(None);
        }
        Ok(Some(
            self.purged_on(&file.hash)
                .await?
                .map(|(_, at)| at)
                .unwrap_or_default(),
        ))
    }

    /// Give the paths and the time of the purge of one hash.
    /// # Arguments
    /// * `hash` - The hash.
    /// # Returns
    /// The paths, in order and joined by `, `, and the time, or `None` when no purge
    /// removed the hash.
    /// # Errors
    /// Refuses SQL failures.
    pub(super) async fn purged_on(
        &mut self,
        hash: &str,
    ) -> Result<Option<(String, String)>, StorageError> {
        let rows = self
            .query_bound(
                "SELECT group_concat(path,', '),max(purged_at) FROM (SELECT path,purged_at FROM g_purged WHERE artifact_hash=?1 ORDER BY path)",
                vec![Value::Text(hash.into())],
            )
            .await?;
        purged_row(&rows)
    }

    /// Refuse to save bytes that a purge removed, in the name of a command.
    ///
    /// Each writer of `g_file_undo` calls it before it saves bytes. The writers are a
    /// revert, an update or a checkout, and the swap of an undo or a redo. A purge removed these
    /// bytes from the SQLite file, so the command refuses them, as a commit of them
    /// does.
    /// # Arguments
    /// * `command` - The name of the command, for the refusal.
    /// * `path` - The path of the working file.
    /// * `bytes` - The bytes.
    /// # Returns
    /// Success when no purge removed the bytes. The method hashes them only when the
    /// SQLite file holds a purge record.
    /// # Errors
    /// Refuses bytes that a purge removed, naming the purge, and SQL failures.
    pub(super) async fn refuse_purged_bytes(
        &mut self,
        command: &str,
        path: &str,
        bytes: &[u8],
    ) -> Result<(), StorageError> {
        if !self.any_purge().await? {
            return Ok(());
        }
        let Some(hash) = self.purged_hash_of(bytes).await? else {
            return Ok(());
        };
        let (paths, at) = self.purged_on(&hash).await?.unwrap_or_default();
        Err(StorageError::state(format!(
            "{command} refuses: the working file {path} holds the bytes of the version {hash} of {paths}, which gos v purge removed on {at}, and {command} would save them for undo; Gossil does not store them again. Change or remove the working file, then run {command} again"
        )))
    }

    /// Read each check-in but the shared root, which names no file, with its files, its
    /// scope, its branch and whether it is a leaf.
    /// # Arguments
    /// * `principal` - The owner.
    /// * `limits` - The ceilings of one artifact.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// The check-ins in RID order.
    /// # Errors
    /// Refuses a manifest that the walk refuses, exhausted work and SQL failures.
    async fn purge_checkins(
        &mut self,
        principal: &crate::storage::policy::Principal,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut super::ParseWork,
    ) -> Result<Vec<Checkin>, StorageError> {
        let rows = bounded_rows(
            self,
            "SELECT b.uuid,EXISTS(SELECT 1 FROM private p WHERE p.rid=e.objid),coalesce((SELECT CAST(x.value AS TEXT) FROM tagxref x JOIN tag t ON t.tagid=x.tagid WHERE t.tagname='branch' AND x.rid=e.objid AND x.tagtype>0),''),EXISTS(SELECT 1 FROM leaf l WHERE l.rid=e.objid) FROM event e JOIN blob b ON b.rid=e.objid WHERE e.type='ci' AND EXISTS(SELECT 1 FROM plink k WHERE k.cid=e.objid) ORDER BY e.objid",
            vec![],
            ROWS,
            8192,
            work,
        )
        .await?;
        let mut checkins = Vec::with_capacity(rows.len());
        for row in rows {
            let [hash, private, branch, leaf] = columns(&row, "purge check-in row invalid")?;
            let hash = text(hash, "check-in hash")?;
            let commit = self
                .recorded_version(principal, &hash, limits, work, parse)
                .await?;
            let branch = text(branch, "branch")?;
            checkins.push(Checkin {
                commit,
                private: integer(private, "private flag")? != 0,
                part: part_of(&branch),
                branch,
                leaf: integer(leaf, "leaf flag")? != 0,
            });
        }
        Ok(checkins)
    }

    /// Plan one purge of every path of a command together, and refuse it before any
    /// effect when a rule forbids it.
    ///
    /// A version is removed when a selected commit holds it at one of the paths. It is
    /// kept, and the purge refused, only when a path or a commit outside the selection
    /// also holds it. The empty version is never removed.
    /// # Arguments
    /// * `paths` - The paths.
    /// * `selection` - The commits that the purge selects.
    /// * `names` - The name of each native compartment, by registry ID.
    /// * `checkins` - Every check-in, from [`Self::purge_checkins`].
    /// * `work` - The operation ledger.
    /// # Returns
    /// The versions to remove, the plan of each path, and the check of the working
    /// copies of each path, which [`Self::refuse_shown`] runs.
    /// # Errors
    /// Refuses a path that no selected private commit names, a path that private commits
    /// of two parts name when no part is given, a path with no bytes left, an open
    /// update journal, public bytes and a tip of a branch of the code that holds a path.
    /// Also refuses bytes that a commit or a path outside the selection holds, and SQL
    /// failures.
    async fn plan_purge(
        &mut self,
        paths: &[&str],
        selection: &Selection,
        names: &BTreeMap<String, String>,
        checkins: &[Checkin],
        work: &mut Budget,
    ) -> Result<Planned, StorageError> {
        // An open update journal holds the hashes of the files that it moves.
        let journal = bounded_rows(
            self,
            "SELECT checkout_id FROM g_journal ORDER BY checkout_id LIMIT 1",
            vec![],
            1,
            4096,
            work,
        )
        .await?;
        if let Some(row) = journal.first() {
            let checkout = text(&row[0], "checkout ID")?;
            return Err(StorageError::state(format!(
                "purge refuses: an update journal is open in the working copy {checkout}; run any write command there, such as gos v update, to finish it, then purge again"
            )));
        }
        let mut removed = Removed::new();
        // Each pair of a selected commit and a path that the purge takes from it.
        let mut selection_pairs: BTreeSet<(&str, &str)> = BTreeSet::new();
        // The parts that the purge selects for some path.
        let mut selected_parts: BTreeSet<Part> = BTreeSet::new();
        let mut plans = Vec::with_capacity(paths.len());
        let mut checks = Vec::with_capacity(paths.len());
        for &path in paths {
            let names_path =
                |checkin: &Checkin| checkin.commit.files.iter().any(|file| file.path == path);
            let public = checkins
                .iter()
                .find(|checkin| !checkin.private && names_path(checkin));
            // The parts whose commits name the path. A public commit is a commit of the
            // code.
            let holders: BTreeSet<Part> = checkins
                .iter()
                .filter(|checkin| names_path(checkin))
                .map(|checkin| {
                    if checkin.private {
                        checkin.part.clone()
                    } else {
                        None
                    }
                })
                .collect();
            let parts: BTreeSet<Part> = match selection {
                Selection::Alone => {
                    if holders.len() > 1 {
                        return Err(StorageError::state(format!(
                            "purge refuses: commits of more than one part name {path}: {}. Give --compartment for each part to purge, with main for the code, such as {}",
                            parts_label(&holders, names),
                            holders
                                .iter()
                                .map(|part| format!("--compartment {}", part_option(part, names)))
                                .collect::<Vec<_>>()
                                .join(" ")
                        )));
                    }
                    holders.clone()
                }
                Selection::Branch(_) => [None].into(),
                Selection::Parts(parts) => parts.clone(),
            };
            let selected: Vec<&Checkin> = checkins
                .iter()
                .filter(|checkin| {
                    checkin.private
                        && names_path(checkin)
                        && parts.contains(&checkin.part)
                        && match selection {
                            Selection::Branch(branch) => &checkin.branch == branch,
                            _ => true,
                        }
                })
                .collect();
            if selected.is_empty() {
                return Err(StorageError::state(match selection {
                    Selection::Branch(branch) => format!(
                        "purge refuses: no private commit of the branch {branch} names {path}"
                    ),
                    Selection::Parts(parts) => format!(
                        "purge refuses: no private commit of {} names {path}",
                        parts_label(parts, names)
                    ),
                    Selection::Alone => format!("purge refuses: no private commit names {path}"),
                }));
            }
            // The bytes are public: a public commit of the selected code names the path.
            if parts.contains(&None)
                && let Some(checkin) = public
            {
                return Err(StorageError::state(format!(
                    "purge refuses: the bytes are public, because the public commit {} names {path}; this slice purges only private commits",
                    checkin.commit.hash
                )));
            }
            // The tip of a selected branch of the code still holds the path. The tip of a
            // branch of a compartment may hold it. A working copy that shows such a C holds
            // no row of a purged working file, and the next C leaves the path out (the
            // section "Purge" of the compartment branches amendment). A working copy that
            // tracks the path refuses in `refuse_shown`.
            if let Some(checkin) = selected
                .iter()
                .find(|checkin| checkin.leaf && checkin.part.is_none())
            {
                return Err(StorageError::state(format!(
                    "purge refuses: the tip {} of the branch {} still holds {path}; remove it with gos v rm --path {path}, commit, then purge again",
                    checkin.commit.hash, checkin.branch
                )));
            }
            let mut hashes: BTreeMap<i64, String> = BTreeMap::new();
            let mut empty = None;
            for checkin in &selected {
                selection_pairs.insert((checkin.commit.hash.as_str(), path));
                for file in &checkin.commit.files {
                    if file.path != path || file.rid == 0 {
                        continue;
                    }
                    if empty_hash(&file.hash) {
                        empty = Some(file.hash.clone());
                        continue;
                    }
                    hashes.insert(file.rid, file.hash.clone());
                    removed
                        .entry(file.hash.clone())
                        .or_insert_with(|| (file.rid, BTreeSet::new()))
                        .1
                        .insert(path.to_owned());
                }
            }
            if hashes.is_empty() {
                return Err(StorageError::state(format!(
                    "purge refuses: no version of {path} in the selected commits holds bytes to purge; each one is empty or already purged, as gos v purge list shows"
                )));
            }
            let taken: BTreeSet<Part> = selected
                .iter()
                .map(|checkin| checkin.part.clone())
                .collect();
            let mut compartments: Vec<String> = taken
                .iter()
                .flatten()
                .map(|id| part_option(&Some(id.clone()), names))
                .collect();
            compartments.sort();
            selected_parts.extend(parts.iter().cloned());
            checks.push(ShownCheck {
                path: path.to_owned(),
                chosen: selected
                    .iter()
                    .map(|checkin| checkin.commit.hash.clone())
                    .collect(),
                parts,
            });
            plans.push(PurgePlan {
                path: path.to_owned(),
                hashes: hashes.into_values().collect(),
                commits: selected
                    .iter()
                    .map(|checkin| checkin.commit.hash.clone())
                    .collect(),
                empty,
                compartments,
                code: taken.contains(&None),
            });
        }
        for (hash, (rid, paths)) in &removed {
            let path = paths.iter().next().map_or("", String::as_str);
            if bounded_scalar(
                self,
                "SELECT count(*) FROM private WHERE rid=?1",
                vec![Value::Integer(*rid)],
                work,
            )
            .await?
                == 0
            {
                return Err(StorageError::state(format!(
                    "purge refuses: the bytes are public, because the version {hash} of {path} is a public artifact"
                )));
            }
            // Stock `fossil uv add` keeps its own copy of the bytes, which a sync sends.
            let names = bounded_rows(
                self,
                "SELECT name FROM unversioned WHERE hash=?1 ORDER BY name LIMIT 1",
                vec![Value::Text(hash.clone())],
                1,
                16384,
                work,
            )
            .await?;
            if let Some(row) = names.first() {
                let name = text(&row[0], "unversioned name")?;
                return Err(StorageError::state(format!(
                    "purge refuses: the bytes are public, because the unversioned file {name} holds the version {hash} of {path}; remove it with fossil uv rm {name}, then purge again"
                )));
            }
        }
        // A path or a commit outside the selection holds the same bytes.
        for checkin in checkins {
            for file in &checkin.commit.files {
                let Some((_, paths)) = removed.get(&file.hash) else {
                    continue;
                };
                if !selection_pairs.contains(&(checkin.commit.hash.as_str(), file.path.as_str())) {
                    let path = paths.iter().next().map_or("", String::as_str);
                    // A public commit counts as the code.
                    let part = checkin.part.clone().filter(|_| checkin.private);
                    let name_it = if paths.contains(&file.path) {
                        ""
                    } else {
                        "name that path in the same purge, and "
                    };
                    let advice = if matches!(selection, Selection::Branch(_))
                        || selected_parts.contains(&part)
                    {
                        "name that path in the same purge to remove both".to_owned()
                    } else {
                        format!(
                            "{name_it}give --compartment for each part, --compartment {} included, to remove both",
                            part_option(&part, names)
                        )
                    };
                    return Err(StorageError::state(format!(
                        "purge refuses: the bytes of {path} at {} are also the file {} of the commit {} of {}, which the purge keeps; {advice}",
                        file.hash,
                        file.path,
                        checkin.commit.hash,
                        part_label(&part, names)
                    )));
                }
            }
        }
        for (hash, (rid, paths)) in &removed {
            let path = paths.iter().next().map_or("", String::as_str);
            if bounded_scalar(
                self,
                "SELECT EXISTS(SELECT 1 FROM event WHERE objid=?1) OR EXISTS(SELECT 1 FROM tagxref WHERE rid=?1) OR EXISTS(SELECT 1 FROM plink WHERE cid=?1 OR pid=?1) OR EXISTS(SELECT 1 FROM attachment WHERE src=?2)",
                vec![Value::Integer(*rid), Value::Text(hash.clone())],
                work,
            )
            .await?
                != 0
            {
                return Err(StorageError::state(format!(
                    "purge refuses: the bytes of {path} at {hash} are also another artifact, such as a check-in, a tag or an attachment, which the purge keeps"
                )));
            }
        }
        Ok((removed, plans, checks))
    }

    /// Refuse a purge while a working copy shows a path that it removes.
    ///
    /// A working copy shows the path when its code is at a selected commit, when it
    /// tracks a removed version, or when it has a pending add of the path in a selected
    /// part. A working copy that only shows a selected check-in C of a compartment, and
    /// holds no row of the path, is no reason to refuse (the section "Purge" of the
    /// compartment branches amendment). The refusal gives the command to run there for
    /// each one. For a working file of a compartment, `gos v update` takes in the C that
    /// the working copy should show. `gos v rm --path PATH` with a commit leaves the path
    /// out of the next C, and the working file stays on disk. When the working copy holds
    /// the compartment back (the held rule of the take-in), the refusal gives the reason,
    /// because neither command moves it.
    /// The advice to update says to copy out each edit that the take-in refuses before a
    /// revert, because the update replaces the saved state of the revert. Each advice to
    /// update also says when the working copy has a saved undo state.
    /// # Arguments
    /// * `check` - The path, its selected commits and its parts.
    /// * `rids` - The RID of each version that the purge removes.
    /// * `names` - The name of each native compartment, by registry ID.
    /// * `context` - The owner and the ceilings.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// Success when no working copy shows the path.
    /// # Errors
    /// Lists each such working copy with the command to run there, the refusals of the
    /// reads, and SQL failures.
    async fn refuse_shown(
        &mut self,
        check: &ShownCheck,
        rids: &BTreeSet<i64>,
        names: &BTreeMap<String, String>,
        context: (&Principal, AdmissionLimits, TrackingLimits),
        work: &mut Budget,
        parse: &mut super::ParseWork,
    ) -> Result<(), StorageError> {
        let (principal, limits, tracking) = context;
        let path = check.path.as_str();
        let rows = bounded_rows(
            self,
            "SELECT c.checkout_id,c.root,c.head,(SELECT v.compartment FROM g_vfile v WHERE v.checkout_id=c.checkout_id AND v.pathname=?1),(SELECT v.rid FROM g_vfile v WHERE v.checkout_id=c.checkout_id AND v.pathname=?1),EXISTS(SELECT 1 FROM g_vvar u WHERE u.checkout_id=c.checkout_id AND u.name='undo_available') FROM g_checkout c ORDER BY c.checkout_id",
            vec![Value::Text(path.into())],
            ROWS,
            1 << 20,
            work,
        )
        .await?;
        let mut shown = Vec::new();
        for row in rows {
            let [id, root, head, owner, rid, saved] = columns(&row, "purge checkout row invalid")?;
            let (id, root, head) = (
                text(id, "checkout ID")?,
                text(root, "checkout root")?,
                text(head, "checkout head")?,
            );
            let owner: Part = match owner {
                Value::Null => None,
                other => Some(text(other, "compartment of a tracked row")?),
            };
            let rid = match rid {
                Value::Null => None,
                other => Some(integer(other, "RID of a tracked row")?),
            };
            // An update replaces the saved undo state, so the advice says so first.
            let saved = integer(saved, "saved undo state")? != 0;
            let update = |command: String| {
                if saved {
                    format!(
                        "{command}; that working copy has a saved undo state, which the update replaces, so first run gos v undo in {root} if you want that state back"
                    )
                } else {
                    command
                }
            };
            let removed_row = rid.is_some_and(|rid| rids.contains(&rid));
            let pending = rid == Some(0) && check.parts.contains(&owner);
            let at_head = check.chosen.contains(&head);
            if !at_head && !removed_row && !pending {
                continue;
            }
            let fix = if !std::path::Path::new(&root).is_dir() {
                format!("its folder {root} is gone, so run gos v close --force for it")
            } else if let (true, Some(compartment)) = (removed_row, &owner) {
                let name = part_option(&owner, names);
                match self
                    .held_reason(&id, compartment, (principal, limits, tracking), work, parse)
                    .await?
                {
                    Some(reason) => format!(
                        "gos v update in {root} keeps the compartment {name} at an older check-in, because {reason}; close that working copy with gos v close"
                    ),
                    None => update(format!(
                        "it tracks {path} at a version that the purge removes. Run gos v update in {root} when the check-in of the compartment {name} that it takes in lacks {path}; when the update refuses an edit of a working file that it changes too, copy each such edit out of the working copy before you revert it with gos v revert --path PATH, because that update replaces the saved state of the revert. Otherwise run gos v rm --path {path} and gos v commit there, then delete the working file, since gos v add would track it again"
                    )),
                }
            } else if pending && !at_head {
                format!(
                    "it has a pending add of {path}, so run gos v rm --path {path} in {root}, which keeps the working file"
                )
            } else {
                update(format!("run gos v update in {root}"))
            };
            shown.push(format!("  the working copy {id}: {fix}"));
        }
        if shown.is_empty() {
            return Ok(());
        }
        Err(StorageError::state(format!(
            "purge refuses: a working copy still shows {path}; a command writes only in its own working copy, so first, in each one:\n{}",
            shown.join("\n")
        )))
    }

    /// Say why a working copy keeps a compartment at the check-in C that it shows, by the
    /// held rule of the take-in.
    /// # Arguments
    /// * `checkout` - The working copy.
    /// * `compartment` - The registry ID of the compartment.
    /// * `context` - The owner and the ceilings.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// The reason, or `None` when `gos v update` takes the tip in.
    /// # Errors
    /// Refuses rows that the proof refuses, and SQL failures.
    async fn held_reason(
        &mut self,
        checkout: &str,
        compartment: &str,
        context: (&Principal, AdmissionLimits, TrackingLimits),
        work: &mut Budget,
        parse: &mut super::ParseWork,
    ) -> Result<Option<String>, StorageError> {
        let (principal, limits, tracking) = context;
        let parts = self
            .targeted_rows(principal, checkout, limits, work, parse)
            .await?;
        // Only a compartment that the working copy shows behind its tip can be held.
        let behind = parts
            .iter()
            .filter_map(|part| part.tip.as_ref().map(|tip| (part, tip)))
            .filter(|(part, tip)| {
                part.id == compartment
                    && part.shown.as_ref().map(|commit| &commit.hash) != Some(*tip)
            });
        let mut reason = None;
        for (part, tip) in behind {
            let tip = super::compartment_branch::working_part(
                self.recorded_version(principal, tip, limits, work, parse)
                    .await?,
            );
            let code = self.code_paths(checkout, tracking, work).await?;
            reason = super::take_in::held_back(part, &tip, &code).and_then(|held| held.held);
        }
        Ok(reason)
    }

    /// Remove the planned versions, and write the record of the purge.
    ///
    /// The record is one row of `shun` for each hash, and one row of `g_purged` for each
    /// hash and path.
    /// # Arguments
    /// * `removed` - The RID and the paths of each version to remove, by hash.
    /// * `chosen` - The hash of each selected commit.
    /// * `work` - The operation ledger.
    /// # Returns
    /// Success after every row is written.
    /// # Errors
    /// Refuses a kept artifact that stays a delta of a removed one, exhausted work and
    /// SQL failures.
    async fn remove_versions(
        &mut self,
        removed: &Removed,
        chosen: &BTreeSet<String>,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        let rids: BTreeSet<i64> = removed.values().map(|(rid, _)| *rid).collect();
        // Store in full each kept artifact whose delta source is removed, as
        // `fossil purge` does.
        let mut rewritten = BTreeSet::new();
        for rid in &rids {
            let dependents = bounded_rows(
                self,
                "SELECT rid FROM delta WHERE srcid=?1 ORDER BY rid",
                vec![Value::Integer(*rid)],
                ROWS,
                64,
                work,
            )
            .await?;
            for row in dependents {
                let dependent = integer(&row[0], "delta RID")?;
                if !rids.contains(&dependent) {
                    self.undelta(dependent, work, &mut rewritten).await?;
                }
            }
        }
        for rid in &rids {
            let left = bounded_scalar(
                self,
                "SELECT count(*) FROM delta WHERE srcid=?1",
                vec![Value::Integer(*rid)],
                work,
            )
            .await?;
            let own = bounded_scalar(
                self,
                "SELECT count(*) FROM delta d WHERE d.srcid=?1 AND d.rid IN (SELECT value FROM json_each(?2))",
                vec![
                    Value::Integer(*rid),
                    Value::Text(format!(
                        "[{}]",
                        rids.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
                    )),
                ],
                work,
            )
            .await?;
            refuse_kept_delta(left, own)?;
        }
        self.prove_rewritten(&rewritten, work).await?;
        for (hash, (rid, paths)) in removed {
            let id = Value::Integer(*rid);
            for sql in [
                "DELETE FROM delta WHERE rid=?1 OR srcid=?1",
                "DELETE FROM private WHERE rid=?1",
                "DELETE FROM g_private_ledger WHERE rid=?1",
                "DELETE FROM unclustered WHERE rid=?1",
                "DELETE FROM unsent WHERE rid=?1",
                "DELETE FROM phantom WHERE rid=?1",
                "DELETE FROM blob WHERE rid=?1",
                "UPDATE mlink SET fid=0 WHERE fid=?1",
                "UPDATE mlink SET pid=0 WHERE pid=?1",
            ] {
                self.execute_bound(sql, vec![id.clone()]).await?;
            }
            self.execute_bound(
                "INSERT INTO shun(uuid,mtime,scom) VALUES(?1,unixepoch(),?2)",
                vec![Value::Text(hash.clone()), Value::Text(SHUN_COMMENT.into())],
            )
            .await?;
            for path in paths {
                self.execute_bound(
                    "INSERT INTO g_purged(artifact_hash,path,purged_at) VALUES(?1,?2,strftime('%Y-%m-%d %H:%M:%S','now'))",
                    vec![Value::Text(hash.clone()), Value::Text(path.clone())],
                )
                .await?;
                // A saved row of a removed version would put it back, so that state goes.
                // A saved row of the path at another version, or of another part, holds no
                // removed byte, and its state stays.
                let saved = bounded_rows(
                    self,
                    "SELECT checkout_id FROM g_undo_vfile WHERE rid=?1 OR mrid=?1",
                    vec![id.clone()],
                    ROWS,
                    4096,
                    work,
                )
                .await?;
                for row in saved {
                    let checkout = text(&row[0], "checkout ID")?;
                    self.reset_undo(&checkout, work).await?;
                }
            }
        }
        // A saved row of any path can hold the removed bytes, so the state of each
        // working copy that holds one goes too. So does a saved state that shows a
        // selected check-in C of a compartment, which an undo would show again.
        let mut held: BTreeSet<String> = self
            .purged_undo_rows()
            .await?
            .into_iter()
            .map(|(checkout, _, _)| checkout)
            .collect();
        for commit in chosen {
            let saved = bounded_rows(
                self,
                "SELECT checkout_id FROM g_vvar WHERE name='undo_compartments' AND instr(value||' ',':'||?1||' ')>0",
                vec![Value::Text(commit.clone())],
                ROWS,
                4096,
                work,
            )
            .await?;
            for row in saved {
                held.insert(text(&row[0], "checkout ID")?);
            }
        }
        // A saved state whose version of the code is a selected commit would show it again.
        for commit in chosen {
            let saved = bounded_rows(
                self,
                "SELECT v.checkout_id FROM g_vvar v JOIN blob b ON CAST(b.rid AS TEXT)=CAST(v.value AS TEXT) WHERE v.name='undo_checkout' AND b.uuid=?1",
                vec![Value::Text(commit.clone())],
                ROWS,
                4096,
                work,
            )
            .await?;
            for row in saved {
                held.insert(text(&row[0], "checkout ID")?);
            }
        }
        for checkout in held {
            self.reset_undo(&checkout, work).await?;
        }
        // The mark of the admitted artifacts must not pass the end of the file.
        self.execute_bound(
            "UPDATE g_admitted SET rid=(SELECT coalesce(max(rid),0) FROM blob) WHERE rid>(SELECT coalesce(max(rid),0) FROM blob)",
            vec![],
        )
        .await?;
        self.execute_bound(MARK_UNWIPED, vec![Value::Text(UNWIPED.into())])
            .await?;
        Ok(())
    }
}

impl LocalOwnerRepository {
    /// Purge every version of each path from the private commits, or plan it.
    ///
    /// The purge takes the private commits of one part of the history, the code or one
    /// native compartment, as [`PurgeRequest::scope`] selects it. With
    /// [`PurgeScope::Alone`], the commits that name a path must all be of one part.
    /// [`PurgeScope::Branch`] limits it to one branch of the code, and
    /// [`PurgeScope::Parts`] selects each named part, `main` for the code.
    ///
    /// Without `apply`, the method reads one snapshot and changes nothing. With it, it
    /// plans every path together in one write transaction with
    /// `PRAGMA secure_delete=ON`. It removes the versions and writes the record and the
    /// row `gossil-purge-unwiped`. It runs the full proof of `gos v verify` in the same transaction
    /// and commits, so a refusal of any path changes nothing. The caller then runs
    /// [`Self::finish_purge`], whose failure leaves the purge committed.
    /// # Arguments
    /// * `request` - The paths, the scope, and whether to remove the bytes.
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `tracking` - The path ceilings.
    /// # Returns
    /// The plan of each path.
    /// # Errors
    /// Refuses an invalid path, a branch of a compartment, a compartment name that names no native compartment or comes twice, each refusal
    /// of the plan, and a working copy that shows a path, before any effect. Also refuses
    /// the checks of each write, and SQL failures.
    pub async fn purge_files(
        &mut self,
        request: PurgeRequest<'_>,
        limits: AdmissionLimits,
        tracking: TrackingLimits,
    ) -> Result<PurgeOutcome, StorageError> {
        // A captured path, below `.gossil/capture/`, is a path too.
        for path in request.paths {
            capture::checked_name(path, tracking)?;
        }
        if let PurgeScope::Branch(branch) = request.scope
            && super::compartment_branch::reserved(branch)
        {
            return Err(StorageError::state(format!(
                "purge refuses --branch {branch}: it is the branch of a compartment; give --compartment NAME with the name that gos v compartment list prints"
            )));
        }
        let (content, mut work, mut parse) = super::verification::proof_ledgers(limits)?;
        let proof = AdmissionLimits {
            content,
            parser: limits.parser,
        };
        let mut tx = if request.apply {
            self.store.begin_write().await?
        } else {
            self.store.begin_read().await?
        };
        let result = async {
            if request.apply {
                // SQLite overwrites each page and each part of a page that the
                // transaction frees.
                tx.query_bound("PRAGMA secure_delete=ON", vec![]).await?;
            }
            tx.check_admission_budgeted(&self.principal, &mut work)
                .await?;
            tx.require_native_checkout().await?;
            tx.check_recording_state(&self.principal, proof, &mut work)
                .await?;
            tx.require_recording_empty_tables().await?;
            let names: BTreeMap<String, String> = tx
                .native_claims(&mut work)
                .await?
                .into_iter()
                .map(|(id, name, _)| (id, name))
                .collect();
            let selection = match request.scope {
                PurgeScope::Branch(branch) => Selection::Branch(branch.to_owned()),
                PurgeScope::Alone => Selection::Alone,
                PurgeScope::Parts(compartments) => {
                    let mut parts = BTreeSet::new();
                    for &name in compartments {
                        let part = match tx.read_scope("purge", Some(name), &mut work).await? {
                            super::compartment_read::ReadScope::One { id, .. } => Some(id),
                            _ => None,
                        };
                        if !parts.insert(part) {
                            return Err(StorageError::state(format!(
                                "purge --compartment: {name:?} is given twice"
                            )));
                        }
                    }
                    Selection::Parts(parts)
                }
            };
            let checkins = tx
                .purge_checkins(&self.principal, proof, &mut work, &mut parse)
                .await?;
            let (removed, plans, checks) = tx
                .plan_purge(request.paths, &selection, &names, &checkins, &mut work)
                .await?;
            drop(checkins);
            let rids: BTreeSet<i64> = removed.values().map(|(rid, _)| *rid).collect();
            for check in &checks {
                tx.refuse_shown(
                    check,
                    &rids,
                    &names,
                    (&self.principal, proof, tracking),
                    &mut work,
                    &mut parse,
                )
                .await?;
            }
            if request.apply {
                let chosen: BTreeSet<String> = checks
                    .iter()
                    .flat_map(|check| check.chosen.iter().cloned())
                    .collect();
                tx.remove_versions(&removed, &chosen, &mut work).await?;
                tx.full_proof(&self.principal, limits, content, &mut work, &mut parse)
                    .await?;
            }
            Ok(plans)
        }
        .await;
        let result = tx.record(result);
        if request.apply && result.is_ok() {
            tx.commit().await?;
        } else {
            tx.rollback().await?;
        }
        Ok(PurgeOutcome { plans: result? })
    }

    /// Finish the wipe of a purge with `VACUUM`, then empty the WAL, then delete the row
    /// `gossil-purge-unwiped`.
    ///
    /// The method first reads the value of the row. It then empties the WAL, so the
    /// frames of the purge and of the writes before it go. It then rewrites every page
    /// with `VACUUM`, and empties the WAL again, so no free page keeps an old version.
    /// Only then does it delete the row, and only when the row still holds the value that
    /// it read. A purge that committed after that read wrote a new value, and its bytes
    /// can be in the WAL after the wipe, so its row stays. The method then empties the
    /// WAL a last time, which may fail without harm.
    /// # Arguments
    /// * `wait` - Wait for the busy timeout of 15,000 ms, or give up at once.
    /// # Returns
    /// `None` when no wipe is unfinished, and `Some(true)` after the wipe, also when
    /// another wipe deleted the row first. `Some(false)` when a reader or a writer of
    /// another process blocked it, or when a purge committed during the wipe and its row
    /// stays.
    /// # Errors
    /// Refuses a store that holds a read snapshot, a failed `VACUUM`, such as for a full
    /// disk, and SQL failures.
    pub async fn finish_purge(&mut self, wait: bool) -> Result<Option<bool>, StorageError> {
        self.finish_purge_between(wait, async |_| Ok(())).await
    }

    /// Finish the wipe as [`Self::finish_purge`] does, and run `between` after the wipe
    /// and before the delete of the row.
    ///
    /// A test passes a `between` that commits another purge there.
    /// # Arguments
    /// * `wait` - Wait for the busy timeout of 15,000 ms, or give up at once.
    /// * `between` - The step between the wipe and the delete.
    /// # Returns
    /// As [`Self::finish_purge`].
    /// # Errors
    /// As [`Self::finish_purge`], and the failure of `between`.
    async fn finish_purge_between(
        &mut self,
        wait: bool,
        between: impl AsyncFnOnce(&mut Self) -> Result<(), StorageError>,
    ) -> Result<Option<bool>, StorageError> {
        let Some(token) = self.unwiped_value().await? else {
            return Ok(None);
        };
        // Empty the WAL, rewrite the free pages, then empty the WAL of the rewrite.
        for vacuum in [false, true] {
            let vacuumed = !vacuum || self.store.vacuum(wait).await?;
            if !vacuumed || !self.store.checkpoint(wait).await? {
                return Ok(Some(false));
            }
        }
        between(self).await?;
        let mut tx = self.store.begin_write().await?;
        let result = async {
            let deleted = tx
                .execute_bound(
                    "DELETE FROM config WHERE name=?1 AND value IS ?2",
                    vec![Value::Text(UNWIPED.into()), token],
                )
                .await?;
            // A miss with no row means that another wipe deleted the same value first.
            // A miss with a row means that a purge committed during the wipe, and its
            // own wipe or a later one deletes the row.
            Ok(deleted != 0
                || tx
                    .query_bound(
                        "SELECT count(*) FROM config WHERE name=?1",
                        vec![Value::Text(UNWIPED.into())],
                    )
                    .await?
                    == vec![vec![Value::Integer(0)]])
        }
        .await;
        let result = tx.record(result);
        tx.commit().await?;
        if !result? {
            return Ok(Some(false));
        }
        // The WAL now holds only the delete of the row, so a blocked checkpoint leaves no
        // purged byte.
        self.store.checkpoint(wait).await?;
        Ok(Some(true))
    }

    /// Say whether the wipe of a purge is unfinished.
    /// # Returns
    /// True while the config row `gossil-purge-unwiped` exists.
    /// # Errors
    /// Refuses SQL failures.
    pub async fn purge_unwiped(&mut self) -> Result<bool, StorageError> {
        Ok(self.unwiped_value().await?.is_some())
    }

    /// Read the value of the config row `gossil-purge-unwiped`.
    /// # Returns
    /// The value, or `None` when the row is missing.
    /// # Errors
    /// Refuses SQL failures.
    async fn unwiped_value(&mut self) -> Result<Option<Value>, StorageError> {
        let mut tx = self.store.begin_read().await?;
        let result = tx
            .query_bound(
                "SELECT value FROM config WHERE name=?1",
                vec![Value::Text(UNWIPED.into())],
            )
            .await;
        let result = tx.record(result);
        tx.rollback().await?;
        Ok(result?
            .into_iter()
            .next()
            .and_then(|row| row.into_iter().next()))
    }

    /// List the record of the purges, as `fossil purge list` lists its graveyard.
    /// # Arguments
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// Each purged hash, its path and its time, by time and then by path and hash.
    /// # Errors
    /// Refuses the checks of each command and SQL failures.
    pub async fn purge_list(
        &mut self,
        limits: AdmissionLimits,
    ) -> Result<Vec<PurgedEntry>, StorageError> {
        let (content, mut work, _) = super::verification::proof_ledgers(limits)?;
        let proof = AdmissionLimits {
            content,
            parser: limits.parser,
        };
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut work)
                .await?;
            tx.require_native_checkout().await?;
            tx.check_recording_state(&self.principal, proof, &mut work)
                .await?;
            let rows = bounded_rows(
                &mut tx,
                "SELECT artifact_hash,path,purged_at FROM g_purged ORDER BY purged_at,path,artifact_hash",
                vec![],
                ROWS,
                16384,
                &mut work,
            )
            .await?;
            rows.iter()
                .map(|row| {
                    let [hash, path, at] = columns(row, "g_purged row invalid")?;
                    Ok(PurgedEntry {
                        hash: text(hash, "purged hash")?,
                        path: text(path, "purged path")?,
                        purged_at: text(at, "purge time")?,
                    })
                })
                .collect()
        }
        .await;
        let result = tx.record(result);
        tx.rollback().await?;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The refusals name the hash and the path, and the hash of saved bytes follows
    /// the length of the purged hash.
    #[test]
    fn refusals_name_the_hash_and_the_path() {
        assert!(missing_artifact("ab", "p").contains("ab of p"));
        assert!(public_tombstone("c", "p", "h").contains("c names p at h"));
        assert!(shown_tombstone("w", "c", "p").contains("w shows the version c"));
        assert_eq!(hash_like(b"", &"0".repeat(40)).len(), 40);
        assert_eq!(hash_like(b"", &"0".repeat(64)).len(), 64);
        assert!(text(&Value::Integer(1), "x").is_err());
        assert!(integer(&Value::Text("1".into()), "x").is_err());
    }

    /// A read of the bytes of a version that a purge removed names the purge, in each
    /// reader of stored content, also one that does not check the tombstone first.
    #[tokio::test]
    async fn a_read_of_a_purged_hash_names_the_purge() {
        let temp = tempfile::tempdir().unwrap();
        let limits = crate::storage::Limits {
            max_stored_bytes: 1 << 20,
            max_output_bytes: 1 << 20,
            max_total_stored_bytes: 1 << 20,
            max_total_decoded_bytes: 1 << 20,
        };
        let mut owner = LocalOwnerRepository::initialize(
            &temp.path().join("repository"),
            super::super::InitializeOptions {
                repository_id: "0123456789abcdef0123456789abcdef01234567",
                owner_id: "owner",
                date: "2026-12-09 00:00:00",
                user: b"Owner",
                password: "secret",
                sha1: false,
                content_limits: limits,
                parse_limits: crate::artifact::ParseLimits {
                    input_bytes: 1 << 20,
                    cards: 32,
                    owned_bytes: 1 << 22,
                    entries: 32,
                },
            },
        )
        .await
        .unwrap();
        let mut tx = owner.store.begin_write().await.unwrap();
        let hash = "a".repeat(64);
        for path in ["b.md", "a.md"] {
            tx.execute_bound(
                "INSERT INTO g_purged(artifact_hash,path,purged_at) VALUES(?1,?2,'2026-12-09 00:00:00')",
                vec![Value::Text(hash.clone()), Value::Text(path.into())],
            )
            .await
            .unwrap();
        }
        assert_eq!(
            tx.purged_on(&hash).await.unwrap(),
            Some(("a.md, b.md".into(), "2026-12-09 00:00:00".into()))
        );
        let error = tx
            .read_recording_content_budget(
                &owner.principal,
                &hash,
                &mut Budget::new(limits).unwrap(),
            )
            .await
            .unwrap_err();
        assert_eq!(error.operation, "a.md, b.md: purged on 2026-12-09 00:00:00");
        let _ = tx.rollback().await;
    }

    /// A purge that commits after a wipe read the row, and before the wipe deletes it,
    /// keeps its row, and the next wipe deletes it.
    #[tokio::test]
    async fn a_wipe_keeps_the_row_of_a_purge_that_commits_during_it() {
        let temp = tempfile::tempdir().unwrap();
        let mut owner = fixture(temp.path()).await;
        assert_eq!(owner.finish_purge(true).await.unwrap(), None);
        mark(&mut owner).await.unwrap();
        let first = owner.unwiped_value().await.unwrap().unwrap();
        let finished = owner
            .finish_purge_between(true, async |owner| mark(owner).await)
            .await
            .unwrap();
        assert_eq!(finished, Some(false));
        let second = owner.unwiped_value().await.unwrap().unwrap();
        assert_ne!(first, second);
        assert_eq!(owner.finish_purge(true).await.unwrap(), Some(true));
        assert!(!owner.purge_unwiped().await.unwrap());
    }

    /// A wipe whose row another wipe deleted first, after the same read of the row,
    /// reports a finished wipe.
    #[tokio::test]
    async fn a_wipe_that_another_wipe_finished_first_is_finished() {
        let temp = tempfile::tempdir().unwrap();
        let mut owner = fixture(temp.path()).await;
        mark(&mut owner).await.unwrap();
        let finished = owner
            .finish_purge_between(true, async |owner| {
                assert_eq!(owner.finish_purge(true).await?, Some(true));
                Ok(())
            })
            .await
            .unwrap();
        assert_eq!(finished, Some(true));
        assert!(!owner.purge_unwiped().await.unwrap());
    }

    /// Write the row of an unfinished wipe, as the transaction of a purge does.
    async fn mark(owner: &mut LocalOwnerRepository) -> Result<(), StorageError> {
        let mut tx = owner.store.begin_write().await?;
        let result = tx
            .execute_bound(MARK_UNWIPED, vec![Value::Text(UNWIPED.into())])
            .await;
        let result = tx.record(result);
        tx.commit().await?;
        result.map(drop)
    }

    /// A new SQLite file with no history.
    async fn fixture(folder: &std::path::Path) -> LocalOwnerRepository {
        let limits = crate::storage::Limits {
            max_stored_bytes: 1 << 20,
            max_output_bytes: 1 << 20,
            max_total_stored_bytes: 1 << 20,
            max_total_decoded_bytes: 1 << 20,
        };
        LocalOwnerRepository::initialize(
            &folder.join("repository"),
            super::super::InitializeOptions {
                repository_id: "0123456789abcdef0123456789abcdef01234567",
                owner_id: "owner",
                date: "2026-12-09 00:00:00",
                user: b"Owner",
                password: "secret",
                sha1: false,
                content_limits: limits,
                parse_limits: crate::artifact::ParseLimits {
                    input_bytes: 1 << 20,
                    cards: 32,
                    owned_bytes: 1 << 22,
                    entries: 32,
                },
            },
        )
        .await
        .unwrap()
    }

    /// The decoders of the rows refuse a row of another shape, and a cell that is not
    /// text prints in its debug form.
    #[test]
    fn the_row_decoders_refuse_another_shape() {
        let one = [Value::Integer(1)];
        assert_eq!(
            columns::<2>(&one, "row invalid").unwrap_err().operation,
            "row invalid"
        );
        assert_eq!(columns::<1>(&one, "row invalid").unwrap(), &one);
        assert_eq!(cell_text(&Value::Integer(7)), "Integer(7)");
        assert_eq!(cell_text(&Value::Text("t".into())), "t");
        assert_eq!(
            purged_row(&[]).unwrap_err().operation,
            "g_purged rows invalid"
        );
        assert_eq!(
            purged_row(&[vec![Value::Integer(1)]])
                .unwrap_err()
                .operation,
            "g_purged row invalid"
        );
        assert_eq!(purged_row(&[vec![Value::Null, Value::Null]]).unwrap(), None);
        assert!(refuse_kept_delta(2, 2).is_ok());
        assert!(
            refuse_kept_delta(2, 1)
                .unwrap_err()
                .operation
                .contains("a kept artifact is too large to store in full")
        );
    }
}
