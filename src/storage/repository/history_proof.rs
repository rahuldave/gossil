//! Compare the native tables with the replay of the history, one check-in at a time.
//!
//! The full proof walks the private chain from the newest check-in to the oldest.
//! After the walk has checked a check-in against its parent,
//! [`WriteTransaction::replay_checkin`](crate::storage::WriteTransaction::replay_checkin) takes the check-in. It reads the rows of that
//! check-in in `plink`, `mlink`, `event` and `tagxref` by their key, compares them
//! and counts them.
//!
//! After the walk, [`WriteTransaction::expect_shared_tables`](crate::storage::WriteTransaction::expect_shared_tables) checks the count of
//! each of those tables, so that a row that no key reaches still changes the count.
//! It reads every other table in pages of 256 rows. So the proof holds the rows of
//! one check-in at a time, and a few facts for each check-in. The replay keeps the
//! RID and the receipt of each check-in, and the walk keeps its hash.
//!
//! The earlier proof built every expected row and read each table whole. The walk
//! makes the same checks. It keeps a difference that it finds until the point where
//! the earlier proof compared the tables. So each defect still gives its message in
//! the same order of the phases of the proof.
//!
//! ## Recommendations
//! Count every table that a key reads, with a scan that uses no index, so that a row
//! that no key reaches still changes the count.
use super::ParseWork;
use super::StorageError;
use super::issue_ticket::AdmittedIssues;
use super::recorded_history::{
    Parents, RecordedCommit, RecordedFile, WalkedCommit, bounded_rows, charge_retained_text,
    parse_owned_recording_budgeted, scalar_i64, validate_retained_rows,
};
use crate::artifact::ArtifactType;
use crate::storage::{WriteTransaction, content::Budget, policy::Principal};
use libsql::Value;
use std::collections::{BTreeMap, BTreeSet};

/// The refusal of a native table that differs from the replay.
pub(super) const DIFFERS: &str = "recording native projection differs";
/// The refusal of a cluster artifact that is not as a stock Fossil writes it.
const CLUSTER: &str = "recording cluster artifact";
/// The refusal of a file whose first use in the history does not own its receipt.
const FIRST_USE: &str = "recording first-use receipt mismatch";

/// The state of the first use of one file artifact, while the walk goes back in time.
///
/// The earlier proof replayed the check-ins oldest first. A file artifact that no older
/// check-in, the shared root or an older manifest named had to carry the receipt of the
/// check-in that named it, and every later use a receipt no later than its check-in.
/// The walk goes newest first, so it keeps what each later use still needs from an
/// older one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FirstUse {
    /// The artifact has an earlier receipt than the oldest check-in that names it so
    /// far, with this receipt. An older check-in must name it too, or it must be the
    /// manifest of an older check-in.
    Owed(i64),
    /// The artifact has a later receipt than a check-in that names it. So its first
    /// use fails, at the oldest check-in that names it, whose receipt this is.
    Late(i64),
}

/// The state that the proof keeps while it walks.
///
/// It holds the facts of each check-in, the first uses that wait, the counts of rows
/// and the first difference of each kind.
pub(super) struct Replay {
    /// The RID of the shared root.
    shared_rid: i64,
    /// The stored date of the shared root, which each check-in of the shared line
    /// inherits in its tag rows.
    shared_date: Value,
    /// The private branch, the value of each `branch` tag row.
    branch: String,
    /// The ceiling of the bytes of one row.
    width: usize,
    /// The RID and receipt of each check-in, newest first.
    checkins: Vec<(i64, i64)>,
    /// The RID and receipt of each private check-in, newest first.
    private: Vec<(i64, i64)>,
    /// The file artifacts whose first use waits for an older check-in.
    first_use: BTreeMap<i64, FirstUse>,
    /// The first failure of the replay in the order of the earlier proof, as the
    /// receipt of its check-in, its rank in that check-in and the refusal.
    replay_error: Option<(i64, u8, StorageError)>,
    /// The first table difference that the walk found.
    differs: Option<StorageError>,
    /// The `plink` rows of the check-ins.
    plink: usize,
    /// The `mlink` rows of the check-ins.
    mlink: usize,
    /// The `tagxref` rows of the check-ins.
    tagxref: usize,
    /// The ID of the tag of the private branch, as the rows of the check-ins hold it.
    branch_tag: Option<i64>,
    /// The count of the rows of `g_checkin_scope` of the check-ins W.
    pub(super) scope_rows: usize,
    /// The first check-in of each branch, private or shared, as its receipt, its order
    /// key (its RID for a check-in of stock Fossil, else 0) and the name of its tag
    /// `sym-NAME`.
    pub(super) branch_names: Vec<(i64, i64, String)>,
    /// The receipt of the oldest check-in of the private line, which made its tag.
    first_line: Option<i64>,
    /// Each card `T +closed *` of `commit --close` and `T +sym-NAME *` of
    /// `commit --tag` that a check-in holds.
    own_tags: Vec<OwnTag>,
    /// The RID and receipt of each check-in that stock Fossil added.
    foreign: Vec<(i64, i64)>,
    /// The `cherrypick` rows of the Q cards of the check-ins of stock Fossil.
    cherrypick: usize,
}

/// One card `T +closed *` or `T +sym-NAME *` of a check-in, which gives the check-in a
/// row of `tagxref` unless a later control artifact replaced it.
#[derive(Clone, Debug)]
pub(super) struct OwnTag {
    /// The RID of the check-in.
    pub(super) rid: i64,
    /// Its receipt.
    pub(super) receipt: i64,
    /// Its date.
    pub(super) julian: f64,
    /// The name of the tag, `closed` or `sym-NAME`.
    pub(super) tagname: String,
    /// The place of a new `tag` row within the receipt. It is 1 for a tag of an S or
    /// a W, which comes after the name of a new branch, and 3 for a tag of an L,
    /// which comes after the name of the private line.
    pub(super) rank: u8,
    /// The order key of the new `tag` row within the receipt. It is the RID for a
    /// check-in of stock Fossil, whose tags may take their IDs in any order within the
    /// receipt, and 0 for one of Gossil.
    pub(super) order: i64,
}

impl Replay {
    /// Record that the rows of a private branch differ from replay.
    pub(super) fn differ_branch(&mut self) {
        self.differ(StorageError::state(DIFFERS));
    }

    /// Start the replay of a history.
    /// # Arguments
    /// * `shared` - The shared root.
    /// * `branch` - The private branch.
    /// * `width` - The ceiling of the bytes of one row.
    /// # Returns
    /// The empty replay.
    pub(super) fn new(shared: &RecordedCommit, branch: &str, width: usize) -> Self {
        Self {
            shared_rid: shared.rid,
            shared_date: super::native_stored_date(shared.julian),
            branch: branch.to_owned(),
            width,
            checkins: Vec::new(),
            private: Vec::new(),
            first_use: BTreeMap::new(),
            replay_error: None,
            differs: None,
            plink: 0,
            mlink: 0,
            tagxref: 0,
            branch_tag: None,
            scope_rows: 0,
            branch_names: Vec::new(),
            first_line: None,
            own_tags: Vec::new(),
            foreign: Vec::new(),
            cherrypick: 0,
        }
    }

    /// Keep the first failure of the replay in the order of the earlier proof.
    ///
    /// That proof went oldest first, and in each check-in it checked the files, then
    /// the user, then the comment. So the failure with the earliest receipt and then
    /// the lowest rank comes first.
    /// # Arguments
    /// * `receipt` - The receipt of the check-in.
    /// * `rank` - 0 for a file, 1 for the user and 2 for the comment.
    /// * `error` - The refusal.
    fn note(&mut self, receipt: i64, rank: u8, error: StorageError) {
        if self
            .replay_error
            .as_ref()
            .is_none_or(|(r, k, _)| (receipt, rank) < (*r, *k))
        {
            self.replay_error = Some((receipt, rank, error));
        }
    }

    /// Take the card of the user or the comment of a check-in, or note that it is not
    /// UTF-8.
    /// # Arguments
    /// * `receipt` - The receipt of the check-in.
    /// * `rank` - 1 for the user and 2 for the comment.
    /// * `bytes` - The text of the card.
    /// # Returns
    /// The card, or `None` when the text is not UTF-8.
    /// # Errors
    /// Refuses when hashing is unavailable.
    fn card(&mut self, receipt: i64, rank: u8, bytes: &[u8]) -> Result<Option<Card>, StorageError> {
        let what = if rank == 1 {
            "recording actor UTF-8"
        } else {
            "recording comment UTF-8"
        };
        match std::str::from_utf8(bytes) {
            Ok(text) => Card::of(text).map(Some),
            Err(e) => {
                self.note(receipt, rank, StorageError::caused(what, e));
                Ok(None)
            }
        }
    }

    /// Record one use of a file artifact by a check-in, which is older than every
    /// check-in that the walk gave before.
    /// # Arguments
    /// * `rid` - The file artifact.
    /// * `file_receipt` - Its receipt.
    /// * `commit_receipt` - The receipt of the check-in.
    fn use_file(&mut self, rid: i64, file_receipt: i64, commit_receipt: i64) {
        // A late artifact fails at its oldest use, so each older use moves the failure.
        if let Some(FirstUse::Late(_)) = self.first_use.get(&rid) {
            self.first_use.insert(rid, FirstUse::Late(commit_receipt));
            return;
        }
        // This use is older than the one that owed it, so that debt is paid.
        self.first_use.remove(&rid);
        // The shared root is used before every check-in, with the first receipt.
        if rid == self.shared_rid || file_receipt == commit_receipt {
            return;
        }
        let state = if file_receipt < commit_receipt {
            FirstUse::Owed(commit_receipt)
        } else {
            FirstUse::Late(commit_receipt)
        };
        self.first_use.insert(rid, state);
    }

    /// Record a table difference, unless one is already recorded.
    /// # Arguments
    /// * `error` - The refusal.
    fn differ(&mut self, error: StorageError) {
        if self.differs.is_none() {
            self.differs = Some(error);
        }
    }

    /// End the walk, and give the first failure of the replay, then the first table
    /// difference.
    ///
    /// A first use that still waits fails at the check-in that owes it, unless the
    /// artifact is the manifest of an older check-in, which the earlier proof counted
    /// as used, a cluster that a stock Fossil wrote, or an issue. A file whose bytes
    /// are those of a cluster or an issue reuses that artifact, as `fossil commit`
    /// does, and keeps its receive record.
    /// # Arguments
    /// * `clusters` - The RID of each cluster, sorted.
    /// * `issues` - The RID of each issue artifact, sorted.
    /// # Returns
    /// The facts that the comparison of the shared tables needs.
    /// # Errors
    /// Refuses the first failure of the replay, then the first table difference.
    pub(super) fn finish(
        mut self,
        clusters: &[i64],
        issues: &[i64],
    ) -> Result<ReplayFacts, StorageError> {
        let mut checkins: Vec<i64> = self.checkins.iter().map(|(rid, _)| *rid).collect();
        checkins.sort_unstable();
        let waiting = std::mem::take(&mut self.first_use);
        for (rid, state) in waiting {
            match state {
                FirstUse::Late(receipt) => self.note(receipt, 0, StorageError::state(FIRST_USE)),
                FirstUse::Owed(receipt)
                    if checkins.binary_search(&rid).is_err()
                        && clusters.binary_search(&rid).is_err()
                        && issues.binary_search(&rid).is_err() =>
                {
                    self.note(receipt, 0, StorageError::state(FIRST_USE));
                }
                FirstUse::Owed(_) => (),
            }
        }
        if let Some((_, _, error)) = self.replay_error {
            return Err(error);
        }
        if let Some(error) = self.differs {
            return Err(error);
        }
        let mut private: Vec<i64> = self.private.iter().map(|(rid, _)| *rid).collect();
        private.sort_unstable();
        Ok(ReplayFacts {
            first_private: self.first_line,
            private,
            checkins: self.checkins,
            plink: self.plink,
            mlink: self.mlink,
            tagxref: self.tagxref,
            branch_tag: self.branch_tag,
            scope_rows: self.scope_rows,
            branch_names: self.branch_names,
            own_tags: self.own_tags,
            foreign: self.foreign,
            cherrypick: self.cherrypick,
        })
    }
}

/// The facts of the check-ins that the comparison of the shared tables needs.
#[derive(Debug, Default)]
pub(super) struct ReplayFacts {
    /// The RID and receipt of each check-in, newest first.
    pub(super) checkins: Vec<(i64, i64)>,
    /// The RID of each private check-in, sorted.
    pub(super) private: Vec<i64>,
    /// The receipt of the oldest private check-in, which made the tag of the branch.
    pub(super) first_private: Option<i64>,
    /// The `plink` rows of the check-ins.
    pub(super) plink: usize,
    /// The `mlink` rows of the check-ins.
    pub(super) mlink: usize,
    /// The `tagxref` rows of the check-ins.
    pub(super) tagxref: usize,
    /// The ID of the tag of the private branch, as the rows of the check-ins hold it.
    pub(super) branch_tag: Option<i64>,
    /// The count of the rows of `g_checkin_scope` of the check-ins W.
    pub(super) scope_rows: usize,
    /// The receipt of each first check-in of a branch, its order key, and the name of
    /// its tag.
    pub(super) branch_names: Vec<(i64, i64, String)>,
    /// Each card `T +closed *` and `T +sym-NAME *` of the check-ins.
    pub(super) own_tags: Vec<OwnTag>,
    /// The RID and receipt of each check-in that stock Fossil added.
    pub(super) foreign: Vec<(i64, i64)>,
    /// The `cherrypick` rows of the Q cards of the check-ins of stock Fossil.
    pub(super) cherrypick: usize,
}

/// The facts against which [`WriteTransaction::expect_shared_tables`] checks the
/// native tables that check-ins and issues share.
pub(super) struct SharedTables {
    /// The RID of the shared root, whose `event` and `tagxref` rows admission checks first.
    pub(super) shared_rid: i64,
    /// The native name of the shared root.
    pub(super) shared_hash: String,
    /// The receive record of the shared root.
    pub(super) shared_receipt: i64,
    /// The facts of the check-ins.
    pub(super) replay: ReplayFacts,
    /// The ID that the tag of the private branch must have, or 0 without a check-in.
    pub(super) branch_tag: i64,
    /// Every `tag` row above the built-in 12, in ID order.
    pub(super) tags: Vec<Vec<Value>>,
    /// For each row of `tags`, the receipt of a tag that stock Fossil may have made,
    /// or `None`. The tags of one such receipt may hold their IDs in any order.
    pub(super) tag_groups: Vec<Option<i64>>,
    /// Every `leaf` row, in RID order.
    pub(super) leaves: Vec<Vec<Value>>,
    /// The cluster artifacts that a stock Fossil wrote.
    pub(super) clusters: Clusters,
    /// The control artifacts of `branch close`, `branch reopen`, `tag add` and
    /// `tag cancel`, with the count of the rows of the tags that they and the cards of
    /// the check-ins give.
    pub(super) controls: super::private_branch::ControlFacts,
    /// The wiki pages that stock Fossil added.
    pub(super) wiki: super::stock_artifacts::WikiFacts,
}

/// The cluster artifacts that a stock Fossil server writes into the repository.
///
/// When a stock clone pulls from a repository whose `unclustered` table holds 100
/// rows or more, `create_cluster` of the Fossil server writes a cluster artifact. It
/// names each artifact of `unclustered`, takes their rows out of the table, and puts
/// the cluster in its place. It gives the cluster a new receive record and a
/// `tagxref` row of the tag `cluster`. The proof admits each such cluster.
#[derive(Debug, Default)]
pub(super) struct Clusters {
    /// The RID of each cluster, sorted.
    pub(super) rids: Vec<i64>,
    /// The receive records of the clusters, sorted, each once.
    pub(super) receipts: Vec<i64>,
    /// The name of each artifact that a cluster names.
    pub(super) names: BTreeSet<String>,
}

/// The length and SHA3-256 digest of a card of a manifest, which the proof compares
/// in place of its text.
struct Card {
    /// The length of the text.
    length: usize,
    /// The digest of the text.
    digest: Vec<u8>,
}

impl Card {
    /// Take the length and digest of a text.
    /// # Arguments
    /// * `text` - The text.
    /// # Returns
    /// Its card.
    /// # Errors
    /// Refuses when hashing is unavailable.
    fn of(text: &str) -> Result<Self, StorageError> {
        let digest = crate::content_hash::sha3(text.as_bytes(), 256)
            .ok_or(StorageError::state("recording native hash unavailable"))?;
        Ok(Self {
            length: text.len(),
            digest,
        })
    }

    /// Say whether a text is the text of this card.
    /// # Arguments
    /// * `text` - The text.
    /// # Returns
    /// True when the length and the digest match.
    fn is(&self, text: &str) -> bool {
        text.len() == self.length
            && crate::content_hash::sha3(text.as_bytes(), 256).is_some_and(|d| d == self.digest)
    }
}

/// Say whether one row of `event` is the row that replay of a check-in gives.
///
/// The two dates may differ from `date` by less than a millisecond. Fossil's
/// `fossil test-crosslink` writes the row again with the date of its own sums, also
/// for a check-in of Gossil, and the D card gives the date to the millisecond. The
/// `mtime` may also be lower, as [`super::recorded_history::fudged_date`] allows, when a
/// stock child dated less than two seconds after the check-in, or at or before it,
/// made Fossil's `time_fudge` move it.
/// # Arguments
/// * `row` - The row, in the column order type, mtime, objid, tagid, uid, bgcolor,
///   euser, user, ecomment, comment, brief and omtime.
/// * `rid` - The RID of the check-in.
/// * `date` - Its native date value.
/// * `julian` - The Julian day of its D card.
/// * `actor` - The card of its user.
/// * `comment` - The card of its comment.
/// * `amended` - The user and the comment that a stock `fossil amend` set, or NULL.
/// # Returns
/// True for the row, with each date near the D card.
fn event_matches(
    row: &[Value],
    rid: i64,
    (date, julian): (&Value, f64),
    actor: &Card,
    comment: &Card,
    amended: &[Value; 2],
) -> bool {
    matches!(
        row,
        [
            Value::Text(kind),
            mtime,
            Value::Integer(objid),
            Value::Null,
            Value::Null,
            Value::Null,
            euser,
            Value::Text(user),
            ecomment,
            Value::Text(text),
            Value::Null,
            omtime,
        ] if kind == "ci" && (mtime == date || super::recorded_history::fudged_date(mtime, julian))
            && *objid == rid && actor.is(user) && comment.is(text)
            && (omtime == date || super::recorded_history::near_date(omtime, julian))
            && *euser == amended[0] && *ecomment == amended[1]
    )
}

/// One `mlink` row that the replay of a check-in gives, keyed by its path.
pub(super) struct ExpectedLink<'a> {
    /// The path, whose `filename` row the `fnid` of the row must name.
    pub(super) path: &'a str,
    /// The `isaux` value.
    pub(super) isaux: i64,
    /// The values mid, fid, pmid, pid, pfnid and mperm. The pfnid of a rename is 0
    /// here, and `prior` names it.
    pub(super) values: [i64; 6],
    /// The prior name of a file that a check-in of stock Fossil renamed.
    pub(super) prior: Option<&'a str>,
}

/// Give the `mlink` rows that replay of one check-in gives, in path order.
///
/// A file that is new or changed against the first parent gives one row. A file of the
/// first parent that the check-in leaves out gives one row with `fid` 0. Against a
/// second parent, a file with a row of the first parent that is new or changed against
/// the second parent gives an auxiliary row. A new file with no auxiliary row came from
/// the second parent, so its row has `pid` -1. So `add_mlink` and `manifest_add_checkin_linkages`
/// of Fossil give the rows.
/// # Arguments
/// * `commit` - The check-in.
/// * `primary` - Its first parent.
/// * `merge` - Its second parent, when it has one.
/// * `renames` - The new and the prior name of each file that a check-in of stock
///   Fossil renamed, from the fourth field of its F card. A rename whose prior name the
///   first parent holds gives a row with that file as `pid` and the prior name as
///   `pfnid`, also when the content is the same, as Fossil's `add_mlink` does.
/// * `picks` - The count of the `+` Q cards of a cherry-pick. Fossil's
///   `manifest_add_checkin_linkages` counts them with the parents, so a new file of a
///   check-in with a parent and a cherry-pick also has `pid` -1.
/// # Returns
/// The rows, sorted by path and `isaux`.
pub(super) fn expected_links<'a>(
    commit: &'a RecordedCommit,
    primary: &'a RecordedCommit,
    merge: Option<&'a RecordedCommit>,
    renames: &'a [(String, String)],
    picks: usize,
) -> Vec<ExpectedLink<'a>> {
    let links_of = 1 + usize::from(merge.is_some()) + picks;
    let find = |files: &'a [RecordedFile], path: &str| {
        files
            .binary_search_by(|file| file.path.as_str().cmp(path))
            .ok()
            .map(|index| &files[index])
    };
    let changed = |old: Option<&RecordedFile>, file: &RecordedFile| {
        old.is_none_or(|old| old.rid != file.rid || old.mode != file.mode)
    };
    let mut links = Vec::new();
    for file in &commit.files {
        let prior = renames
            .iter()
            .find(|(new, _)| *new == file.path)
            .and_then(|(_, prior)| find(&primary.files, prior).map(|old| (prior, old)));
        if let Some((prior, old)) = prior {
            links.push(ExpectedLink {
                path: &file.path,
                isaux: 0,
                values: [commit.rid, file.rid, primary.rid, old.rid, 0, file.mode],
                prior: Some(prior),
            });
            continue;
        }
        let old = find(&primary.files, &file.path);
        if changed(old, file) {
            let mut pid = old.map_or(0, |old| old.rid);
            let aux = merge.and_then(|merge| {
                let other = find(&merge.files, &file.path);
                changed(other, file).then(|| ExpectedLink {
                    path: &file.path,
                    isaux: 1,
                    values: [
                        commit.rid,
                        file.rid,
                        merge.rid,
                        other.map_or(0, |o| o.rid),
                        0,
                        file.mode,
                    ],
                    prior: None,
                })
            });
            // A new file with fewer rows than the parents and the cherry-picks came
            // from one of them, so its row has `pid` -1.
            if links_of > 1 && pid == 0 && 1 + usize::from(aux.is_some()) < links_of {
                pid = -1;
            }
            links.push(ExpectedLink {
                path: &file.path,
                isaux: 0,
                values: [commit.rid, file.rid, primary.rid, pid, 0, file.mode],
                prior: None,
            });
            links.extend(aux);
        }
    }
    for old in &primary.files {
        if find(&commit.files, &old.path).is_none() {
            links.push(ExpectedLink {
                path: &old.path,
                isaux: 0,
                values: [commit.rid, 0, primary.rid, old.rid, 0, 0],
                prior: None,
            });
            // A file of the second parent that the check-in leaves out.
            if let Some(merge) = merge
                && let Some(other) = find(&merge.files, &old.path)
            {
                links.push(ExpectedLink {
                    path: &old.path,
                    isaux: 1,
                    values: [commit.rid, 0, merge.rid, other.rid, 0, 0],
                    prior: None,
                });
            }
        }
    }
    links.sort_by(|a, b| (a.path, a.isaux).cmp(&(b.path, b.isaux)));
    links
}

/// Say whether the `mlink` rows of one check-in are the rows that replay gives.
///
/// Each row carries the name of its `fnid`, which must be the path of the expected
/// row. The `filename` table maps each name to one ID, so the `fnid` is the ID that
/// replay assigns, once [`WriteTransaction::expect_shared_tables`] has checked
/// that each ID follows the first use of its name.
/// # Arguments
/// * `rows` - The rows, each with mid, fid, pmid, pid, fnid, pfnid, mperm, isaux and
///   the name of the `fnid`.
/// * `expected` - The rows of the replay, sorted by path and `isaux`.
/// # Returns
/// True when each row matches one expected row and each expected row is matched.
fn links_match(rows: &[Vec<Value>], expected: &[ExpectedLink<'_>]) -> bool {
    if rows.len() != expected.len() {
        return false;
    }
    let mut used = vec![false; expected.len()];
    for row in rows {
        let [
            Value::Integer(mid),
            Value::Integer(fid),
            Value::Integer(pmid),
            Value::Integer(pid),
            Value::Integer(_),
            Value::Integer(pfnid),
            Value::Integer(mperm),
            Value::Integer(isaux),
            Value::Text(name),
            prior,
        ] = row.as_slice()
        else {
            return false;
        };
        let Ok(index) =
            expected.binary_search_by(|link| (link.path, link.isaux).cmp(&(name.as_str(), *isaux)))
        else {
            return false;
        };
        let link = &expected[index];
        let pfnid = match (link.prior, prior) {
            (None, _) => *pfnid,
            (Some(name), Value::Text(held)) if held == name && *pfnid > 0 => 0,
            _ => return false,
        };
        if used[index] || link.values != [*mid, *fid, *pmid, *pid, pfnid, *mperm] {
            return false;
        }
        used[index] = true;
    }
    true
}

/// Compare the `tag` rows with the rows of the replay.
///
/// A row of Gossil must match exactly. The rows of one receipt of stock Fossil must hold
/// the IDs and the names of the replay, in any order, because Fossil numbers the tags of
/// one pull in the order that it crosslinks the artifacts.
/// # Arguments
/// * `held` - The rows of the table, in ID order.
/// * `expected` - The rows of the replay, in ID order.
/// * `groups` - The receipt of each row of stock Fossil, or `None`.
/// # Returns
/// True when the rows match.
fn tags_match(held: &[Vec<Value>], expected: &[Vec<Value>], groups: &[Option<i64>]) -> bool {
    if held.len() != expected.len() || groups.len() != expected.len() {
        return false;
    }
    let mut start = 0;
    while start < expected.len() {
        let end = groups[start].map_or(start + 1, |receipt| {
            start
                + groups[start..]
                    .iter()
                    .take_while(|group| **group == Some(receipt))
                    .count()
        });
        let names = |rows: &[Vec<Value>]| {
            let mut names: Vec<String> =
                rows.iter().map(|row| format!("{:?}", row.get(1))).collect();
            names.sort_unstable();
            names
        };
        let ids = |rows: &[Vec<Value>]| {
            rows.iter()
                .map(|row| format!("{:?}", row.first()))
                .collect::<Vec<String>>()
        };
        if ids(&held[start..end]) != ids(&expected[start..end])
            || names(&held[start..end]) != names(&expected[start..end])
            || held[start..end].iter().any(|row| row.len() != 2)
        {
            return false;
        }
        start = end;
    }
    true
}

/// Make the query of one page of a table in key order.
/// # Arguments
/// * `select` - The columns and the table, with no `WHERE`.
/// * `key` - The integer key column, which the first column of each row holds.
/// * `next` - True for a page after a key, bound as `?1`.
/// # Returns
/// The query of at most 256 rows.
fn page_sql(select: &str, key: &str, next: bool) -> String {
    if next {
        format!("{select} WHERE {key}>?1 ORDER BY {key} LIMIT 256")
    } else {
        format!("{select} ORDER BY {key} LIMIT 256")
    }
}

impl WriteTransaction<'_> {
    /// Turn the result of one comparison of the walk into a recorded difference.
    ///
    /// A provider failure latches the transaction, so it fails at once. A row over its
    /// ceiling or a row that differs waits, as a difference.
    /// # Arguments
    /// * `replay` - The replay.
    /// * `result` - True when the rows match, or the refusal of the read.
    /// # Returns
    /// Success, unless the transaction latched a failure.
    /// # Errors
    /// Refuses a latched provider failure.
    fn defer(
        &self,
        replay: &mut Replay,
        result: Result<bool, StorageError>,
    ) -> Result<(), StorageError> {
        settle(self.failure.is_some(), replay, result)
    }

    /// Replay one check-in that the walk checked against its parent, and compare its rows.
    ///
    /// It records the first use of each file artifact, and checks that the user and
    /// the comment are UTF-8, as the earlier replay did. Then it reads the `plink`,
    /// `mlink`, `event` and `tagxref` rows of the check-in by their key and compares
    /// them with replay. A difference waits in `replay` until the proof reaches its
    /// comparison of the tables.
    /// # Arguments
    /// * `replay` - The replay.
    /// * `walked` - The check-in, with its user, comment and the receipt of each file.
    ///   The replay takes the user and the comment.
    /// * `parents` - Its parents.
    /// * `work` - The ledger of the operation.
    /// # Returns
    /// Success, also when a difference waits.
    /// # Errors
    /// Refuses a check-in without a user or comment, and a latched provider failure.
    pub(super) async fn replay_checkin(
        &mut self,
        replay: &mut Replay,
        walked: &mut WalkedCommit,
        parents: Parents<'_>,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        let commit = &walked.commit;
        let parent = parents.primary;
        replay.checkins.push((commit.rid, commit.receipt));
        if walked.foreign {
            replay.foreign.push((commit.rid, commit.receipt));
        }
        if parents.private {
            replay.private.push((commit.rid, commit.receipt));
        }
        // The walk goes newest first, so the last L that it gives is the oldest.
        if parents.private && parents.branch.is_none() {
            replay.first_line = Some(commit.receipt);
        }
        // The cards of `commit --close` and `commit --tag` give rows that a later
        // control artifact may replace, so the proof compares them after it admits the
        // control artifacts.
        let close = parents.branch.is_some_and(|branch| branch.close);
        let rank = if parents.private && parents.branch.is_none() {
            3
        } else {
            1
        };
        for tagname in close
            .then(|| "closed".to_owned())
            .into_iter()
            .chain(walked.tags.iter().map(|tag| format!("sym-{tag}")))
        {
            replay.own_tags.push(OwnTag {
                rid: commit.rid,
                receipt: commit.receipt,
                julian: commit.julian,
                tagname,
                rank,
                order: if walked.foreign { commit.rid } else { 0 },
            });
        }
        let mut named = BTreeSet::new();
        for (file, receipt) in commit.files.iter().zip(&walked.receipts) {
            if named.insert(file.rid) {
                // A push of stock Fossil can bring a file in an earlier round trip than
                // its check-in. The proof of the blobs refuses such a file when its
                // receipt is one of Gossil, which made private content public.
                let receipt = if walked.foreign {
                    (*receipt).max(commit.receipt)
                } else {
                    *receipt
                };
                replay.use_file(file.rid, receipt, commit.receipt);
            }
        }
        // Only the digest of each card is compared. The block `{ comment }` moves the
        // text into a temporary that the statement drops, so the proof keeps no copy of
        // a long comment while it reads the `event` row. No test measures this drop:
        // the parse and the built manifest already hold two copies at the peak, so the
        // peak of `verify_comment_memory` is the same without it.
        let actor = walked
            .user
            .take()
            .ok_or(StorageError::state("recording actor missing"))?;
        let comment = walked
            .comment
            .take()
            .ok_or(StorageError::state("recording comment missing"))?;
        let actor = replay.card(commit.receipt, 1, &actor)?;
        let comment = replay.card(commit.receipt, 2, &{ comment })?;
        // A difference or a failure of the replay is already certain.
        let (Some(actor), Some(comment), None, None) =
            (actor, comment, &replay.differs, &replay.replay_error)
        else {
            return Ok(());
        };
        let width = replay.width;
        let mut date = super::native_stored_date(commit.julian);
        // Stock Fossil turns the D card into a Julian day by its own sums, which can
        // differ from Gossil's in the last bits. The rows of a check-in of stock Fossil
        // then hold its value, which must be within a millisecond of the D card. It is
        // read from `omtime`, because Fossil's `time_fudge` may lower `mtime` and never
        // changes `omtime`.
        if walked.foreign
            && let Some(rows) = self
                .keyed(
                    "SELECT coalesce(omtime,mtime) AS d FROM event WHERE objid=?1 AND typeof(d)='real'",
                    Value::Integer(commit.rid),
                    1,
                    64,
                    work,
                )
                .await?
            && let [row] = rows.as_slice()
            && let [Value::Real(stored)] = row.as_slice()
            && (stored - commit.julian).abs() < 1.0e-8
        {
            date = Value::Real(*stored);
        }
        let rid = Value::Integer(commit.rid);
        // Only a later private check-in names its included S as a second parent.
        let merge = parents.included;
        let mut plink = vec![vec![
            Value::Integer(parent.rid),
            rid.clone(),
            Value::Integer(1),
            date.clone(),
            Value::Null,
        ]];
        if let Some(merge) = merge {
            plink.push(vec![
                Value::Integer(merge.rid),
                rid.clone(),
                Value::Integer(0),
                date.clone(),
                Value::Null,
            ]);
        }
        replay.plink += plink.len();
        let result = self
            .keyed(
                "SELECT pid,cid,isprim,mtime,baseid FROM plink WHERE cid=?1 ORDER BY isprim DESC",
                rid.clone(),
                plink.len(),
                width,
                work,
            )
            .await
            .map(|held| held.is_some_and(|held| held == plink));
        self.defer(replay, result)?;
        // Each Q card of a check-in of stock Fossil gives one `cherrypick` row, as
        // Fossil's crosslink does with REPLACE, so a repeated target gives one.
        // A target that the file lacks gives no row, as in Fossil.
        let mut by_parent: BTreeMap<i64, bool> = BTreeMap::new();
        for (target, exclude) in &walked.cherrypicks {
            let parent = self
                .keyed(
                    "SELECT rid FROM blob WHERE uuid=?1",
                    Value::Text(target.clone()),
                    1,
                    width,
                    work,
                )
                .await?
                .and_then(|rows| rows.into_iter().next())
                .and_then(|row| row.into_iter().next());
            by_parent.extend(
                parent
                    .and_then(|parent| parent.as_integer().copied())
                    .map(|parent| (parent, *exclude)),
            );
        }
        let picks: Vec<Vec<Value>> = by_parent
            .into_iter()
            .map(|(parent, exclude)| {
                vec![
                    Value::Integer(parent),
                    rid.clone(),
                    Value::Integer(i64::from(exclude)),
                ]
            })
            .collect();
        replay.cherrypick += picks.len();
        let result = self
            .keyed(
                "SELECT parentid,childid,isExclude FROM cherrypick WHERE childid=?1 ORDER BY parentid",
                rid.clone(),
                picks.len(),
                width,
                work,
            )
            .await
            .map(|held| held.unwrap_or_default() == picks);
        self.defer(replay, result)?;
        let plus = walked
            .cherrypicks
            .iter()
            .filter(|(_, exclude)| !exclude)
            .count();
        let links = expected_links(commit, parent, merge, &walked.renames, plus);
        replay.mlink += links.len();
        let result = self
            .keyed(
                "SELECT m.mid,m.fid,m.pmid,m.pid,m.fnid,m.pfnid,m.mperm,m.isaux,f.name,(SELECT g.name FROM filename g WHERE g.fnid=m.pfnid) FROM mlink m LEFT JOIN filename f ON f.fnid=m.fnid WHERE m.mid=?1",
                rid.clone(),
                links.len(),
                width,
                work,
            )
            .await
            .map(|held| held.is_some_and(|held| links_match(&held, &links)));
        self.defer(replay, result)?;
        // A stock `fossil amend` sets the user or the comment that Fossil shows, in the
        // row of the tag `user` or `comment`, which the proof compares with the
        // control artifacts. The `event` row holds the same values.
        let mut amended = [Value::Null, Value::Null];
        for (index, tag) in [3, 2].into_iter().enumerate() {
            if let Some(rows) = self
                .keyed(
                    "SELECT value FROM tagxref WHERE rid=?1 AND tagid=TAG AND tagtype=1"
                        .replace("TAG", &tag.to_string())
                        .as_str(),
                    rid.clone(),
                    1,
                    width,
                    work,
                )
                .await?
                && let [row] = rows.as_slice()
                && let [value] = row.as_slice()
            {
                amended[index] = value.clone();
            }
        }
        let result = self
            .keyed(
                "SELECT type,mtime,objid,tagid,uid,bgcolor,euser,user,ecomment,comment,brief,omtime FROM event WHERE objid=?1",
                rid.clone(),
                1,
                width,
                work,
            )
            .await
            .map(|held| {
                matches!(held.as_deref(), Some([row]) if event_matches(row, commit.rid, (&date, commit.julian), &actor, &comment, &amended))
            });
        self.defer(replay, result)?;
        if let Some(branch) = parents.branch {
            return self
                .replay_branch_tags(
                    replay,
                    (commit.rid, commit.receipt, &date),
                    branch,
                    walked.foreign,
                    work,
                )
                .await;
        }
        if !parents.private {
            // A check-in of the shared line inherits the two tags of the root.
            replay.tagxref += 2;
            let inherited = |tag: i64, value: Value| {
                vec![
                    Value::Integer(tag),
                    Value::Integer(2),
                    Value::Integer(0),
                    Value::Integer(replay.shared_rid),
                    value,
                    replay.shared_date.clone(),
                    rid.clone(),
                ]
            };
            let expected = [
                inherited(8, Value::Text("trunk".into())),
                inherited(12, Value::Null),
            ];
            let result = self
                .keyed(
                    "SELECT tagid,tagtype,srcid,origid,value,mtime,rid FROM tagxref WHERE rid=?1 AND (tagtype=2 OR (tagtype=0 AND srcid=rid)) ORDER BY tagid",
                    rid.clone(),
                    2,
                    width,
                    work,
                )
                .await
                .map(|held| held.is_some_and(|held| held == expected));
            return self.defer(replay, result);
        }
        replay.tagxref += 3;
        // A first L cancels the branch of its S, and a later L cancels `trunk`.
        let cancel = if parents.included.is_none() {
            self.tag_id(format!("sym-{}", parents.line_cancel), work)
                .await?
        } else {
            Some(12)
        };
        let result = self
            .keyed(
                "SELECT tagid,tagtype,srcid,origid,value,mtime,rid FROM tagxref WHERE rid=?1 AND (tagtype=2 OR (tagtype=0 AND srcid=rid)) ORDER BY tagid",
                rid.clone(),
                3,
                width,
                work,
            )
            .await
            .map(|held| {
            let (Some(held), Some(cancel)) = (held, cancel) else { return false };
            // The row of the tag of the private line is the one other than `branch` and
            // the cancel, above the 12 built-in tags.
            let tag = match held.iter().filter_map(|row| row.first()).find(|tag| !matches!(tag, Value::Integer(id) if *id == 8 || *id == cancel)) {
                Some(Value::Integer(tag)) if *tag > 12 => *tag,
                _ => return false,
            };
            if replay.branch_tag.is_some_and(|known| known != tag) {
                return false;
            }
            replay.branch_tag = Some(tag);
            let row = |tag: i64, kind: i64, value: Value| {
                vec![
                    Value::Integer(tag),
                    Value::Integer(kind),
                    rid.clone(),
                    rid.clone(),
                    value,
                    date.clone(),
                    rid.clone(),
                ]
            };
            let mut expected = vec![
                (8, row(8, 2, Value::Text(replay.branch.clone()))),
                (cancel, row(cancel, 0, Value::Null)),
                (tag, row(tag, 2, Value::Null)),
            ];
            expected.sort_by_key(|(id, _)| *id);
            held.into_iter().eq(expected.into_iter().map(|(_, row)| row))
        });
        self.defer(replay, result)
    }

    /// Compare the `tagxref` rows of a check-in W of a private branch with replay.
    ///
    /// The first W of a branch has the rows of its three T cards, which are `branch` with
    /// the name, the cancel of the branch of its first parent, and `sym-NAME`, each with
    /// the W as its source and origin. A later W inherits `branch` and `sym-NAME` from
    /// the first W of its branch, with no source, that W as origin, and its date, as
    /// Fossil's `tag_propagate` gives them.
    /// # Arguments
    /// * `replay` - The replay.
    /// * `checkin` - The RID, the receipt and the stored date of the W.
    /// * `branch` - Its branch.
    /// * `stock` - True for a check-in of stock Fossil, whose tag rows hold the Julian
    ///   day of its D card, which can differ in the last bits from its `event` row.
    /// * `work` - The ledger of the operation.
    /// # Returns
    /// Success, also when a difference waits.
    /// # Errors
    /// Refuses a latched provider failure.
    async fn replay_branch_tags(
        &mut self,
        replay: &mut Replay,
        checkin: (i64, i64, &Value),
        branch: super::recorded_history::BranchParent<'_>,
        stock: bool,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        let (rid, receipt, date) = checkin;
        let width = replay.width;
        let sym = format!("sym-{}", branch.name);
        // The first W cancels the branch of its parent, which the walk always names.
        let cancel = if branch.start {
            let old = branch.cancel.unwrap_or_default();
            self.tag_id(format!("sym-{old}"), work).await?
        } else {
            Some(0)
        };
        let (Some(sym_id), Some(cancel)) = (self.tag_id(sym.clone(), work).await?, cancel) else {
            replay.differ_branch();
            return Ok(());
        };
        let own = Value::Integer(rid);
        let expected = if branch.start {
            replay
                .branch_names
                .push((receipt, if stock { rid } else { 0 }, sym));
            let row = |tag: i64, kind: i64, value: Value| {
                vec![
                    Value::Integer(tag),
                    Value::Integer(kind),
                    own.clone(),
                    own.clone(),
                    value,
                    date.clone(),
                    own.clone(),
                ]
            };
            let mut rows = vec![
                (8, row(8, 2, Value::Text(branch.name.to_owned()))),
                (cancel, row(cancel, 0, Value::Null)),
                (sym_id, row(sym_id, 2, Value::Null)),
            ];
            for name in branch.extra {
                // A missing tag gives the ID -1, which no row holds, so the rows differ.
                let id = self
                    .tag_id(format!("sym-{name}"), work)
                    .await?
                    .unwrap_or(-1);
                rows.push((id, row(id, 0, Value::Null)));
            }
            rows.sort_by_key(|(id, _)| *id);
            rows.into_iter().map(|(_, row)| row).collect()
        } else {
            let (origin, julian) = branch.origin;
            let inherited = |tag: i64, value: Value| {
                vec![
                    Value::Integer(tag),
                    Value::Integer(2),
                    Value::Integer(0),
                    Value::Integer(origin),
                    value,
                    super::native_stored_date(julian),
                    own.clone(),
                ]
            };
            vec![
                inherited(8, Value::Text(branch.name.to_owned())),
                inherited(sym_id, Value::Null),
            ]
        };
        replay.tagxref += expected.len();
        let result = self
            .keyed(
                "SELECT tagid,tagtype,srcid,origid,value,mtime,rid FROM tagxref WHERE rid=?1 AND (tagtype=2 OR (tagtype=0 AND srcid=rid)) ORDER BY tagid",
                own.clone(),
                expected.len(),
                width,
                work,
            )
            .await
            .map(|held| {
                held.is_some_and(|held| {
                    held.len() == expected.len()
                        && held.iter().zip(&expected).all(|(held, row)| {
                            held.len() == row.len()
                                && held.iter().zip(row).enumerate().all(|(index, (a, b))| {
                                    a == b
                                        || (stock
                                            && index == 5
                                            && matches!(b, Value::Real(b) if super::recorded_history::near_date(a, *b)))
                                })
                        })
                })
            });
        self.defer(replay, result)
    }

    /// Give the ID of a tag by its name.
    /// # Arguments
    /// * `name` - The name of the tag.
    /// * `work` - The ledger of the operation.
    /// # Returns
    /// The ID, or `None` when no tag has the name.
    /// # Errors
    /// Refuses SQL failures.
    pub(super) async fn tag_id(
        &mut self,
        name: String,
        work: &mut Budget,
    ) -> Result<Option<i64>, StorageError> {
        let rows = self
            .keyed(
                "SELECT tagid FROM tag WHERE tagname=?1",
                Value::Text(name),
                1,
                64,
                work,
            )
            .await?;
        if let Some([row]) = rows.as_deref()
            && let [Value::Integer(id)] = row.as_slice()
        {
            return Ok(Some(*id));
        }
        Ok(None)
    }

    /// Read the rows of one key, when there are exactly as many as replay gives.
    ///
    /// The query reads at most one row more than replay gives, so a key with foreign
    /// rows costs no more than an honest one.
    /// # Arguments
    /// * `sql` - The fixed query of one key, bound as `?1`, without a `LIMIT`.
    /// * `key` - The key.
    /// * `expected` - The count of rows that replay gives.
    /// * `width` - The ceiling of the bytes of one row.
    /// * `work` - The ledger of the operation.
    /// # Returns
    /// The rows, or `None` when the key holds another count of rows.
    /// # Errors
    /// Refuses a row over `width`, exhausted work and SQL failures.
    async fn keyed(
        &mut self,
        sql: &str,
        key: Value,
        expected: usize,
        width: usize,
        work: &mut Budget,
    ) -> Result<Option<Vec<Vec<Value>>>, StorageError> {
        let limit = expected.saturating_add(1);
        let sql = format!("{sql} LIMIT {limit}");
        work.charge_decoded(
            limit
                .saturating_mul(512)
                .saturating_add(sql.len())
                .saturating_add(128),
        )?;
        let rows = self.query_bound(&sql, vec![key]).await?;
        if rows.len() != expected {
            return Ok(None);
        }
        validate_retained_rows(&rows, expected, width)?;
        charge_retained_text(&rows, work)?;
        Ok(Some(rows))
    }

    /// Count the rows of one table with a scan that uses no index.
    /// # Arguments
    /// * `sql` - The fixed count query, with `NOT INDEXED`.
    /// * `args` - Its bound values.
    /// * `work` - The ledger of the operation.
    /// # Returns
    /// The count.
    /// # Errors
    /// Refuses a count that is not one integer and SQL failures.
    async fn count_rows(
        &mut self,
        sql: &str,
        args: Vec<Value>,
        work: &mut Budget,
    ) -> Result<usize, StorageError> {
        work.charge_decoded(sql.len() + 64)?;
        let count = scalar_i64(&self.query_bound(sql, args).await?)?;
        usize::try_from(count).map_err(|_| StorageError::state(DIFFERS))
    }

    /// Read one page of a table in key order, and charge it.
    /// # Arguments
    /// * `select` - The columns and the table, with no `WHERE`.
    /// * `key` - The integer key column, which the first column of each row holds.
    /// * `after` - The last key of the page before, or `None` for the first page.
    /// * `width` - The ceiling of the bytes of one row.
    /// * `work` - The ledger of the operation.
    /// # Returns
    /// The rows of the page, and the key of its last row.
    /// # Errors
    /// Refuses a row over `width`, a key that is not an integer and SQL failures.
    async fn page(
        &mut self,
        select: &str,
        key: &str,
        after: Option<i64>,
        width: usize,
        work: &mut Budget,
    ) -> Result<(Vec<Vec<Value>>, Option<i64>), StorageError> {
        let sql = page_sql(select, key, after.is_some());
        let args = after.map(Value::Integer).into_iter().collect();
        work.charge_decoded(sql.len() + 256 * 512 + 128)?;
        let rows = self.query_bound(&sql, args).await?;
        validate_retained_rows(&rows, rows.len(), width)?;
        charge_retained_text(&rows, work)?;
        let last = rows.last().map(|row| integer_key(row)).transpose()?;
        Ok((rows, last))
    }

    /// Read and check each cluster artifact that a stock Fossil server wrote.
    ///
    /// A `tagxref` row of the tag `cluster`, ID 7, marks each cluster, as
    /// `manifest_crosslink` of Fossil writes it: type 1, the cluster as its source and
    /// origin, no value, and a time. The cluster must be public and must parse as a
    /// cluster artifact. [`Self::expect_shared_tables`] then checks that each name it
    /// gives is a public artifact of the repository.
    /// # Arguments
    /// * `principal` - The sealed owner binding of the read.
    /// * `width` - The ceiling of the bytes of one row.
    /// * `work` - The ledger of the operation.
    /// * `parse` - The ledger of the parser.
    /// # Returns
    /// The clusters, with their receipts and the names that they give.
    /// # Errors
    /// Refuses a wrong row, a private cluster, an artifact that is not a cluster,
    /// unreadable content, exhausted limits and SQL failures.
    pub(super) async fn admit_clusters(
        &mut self,
        principal: &Principal,
        width: usize,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<Clusters, StorageError> {
        let mut clusters = Clusters::default();
        let mut after = None;
        loop {
            let (rows, last) = self
                .page(
                    "SELECT t.rid,b.uuid,b.rcvid,t.tagtype,t.srcid,t.origid,t.value IS NULL,typeof(t.mtime),EXISTS(SELECT 1 FROM private p WHERE p.rid=t.rid) FROM tagxref t JOIN blob b ON b.rid=t.rid AND t.tagid=7",
                    "t.rid",
                    after,
                    width,
                    work,
                )
                .await?;
            for row in rows {
                let [
                    Value::Integer(rid),
                    Value::Text(uuid),
                    Value::Integer(rcvid),
                    Value::Integer(1),
                    Value::Integer(source),
                    Value::Integer(origin),
                    Value::Integer(1),
                    Value::Text(time),
                    Value::Integer(0),
                ] = row.as_slice()
                else {
                    return Err(StorageError::state(CLUSTER));
                };
                if source != rid || origin != rid || time != "real" {
                    return Err(StorageError::state(CLUSTER));
                }
                let bytes = self
                    .read_recording_content_budget(principal, uuid, work)
                    .await?;
                let artifact = parse_owned_recording_budgeted(self, bytes, parse, work).await?;
                if artifact.artifact_type() != ArtifactType::Cluster {
                    return Err(StorageError::state(CLUSTER));
                }
                // The parser admits only ASCII hexadecimal names, so
                // `String::from_utf8_lossy` changes no byte. A name that no blob has,
                // such as one in uppercase, fails the count of the names later.
                for child in artifact.cluster_children() {
                    clusters
                        .names
                        .insert(String::from_utf8_lossy(child).into_owned());
                }
                clusters.rids.push(*rid);
                clusters.receipts.push(*rcvid);
            }
            if last.is_none() {
                break;
            }
            after = last;
        }
        clusters.receipts.sort_unstable();
        clusters.receipts.dedup();
        Ok(clusters)
    }

    /// Compare every shared native table with replay of the check-ins and the issues.
    ///
    /// The walk compared the `plink`, `mlink`, `event` and `tagxref` rows of each
    /// check-in by key. Here the count of each of those tables must be the count of
    /// the rows of the replay, and the rows of each issue must match. Each table must
    /// hold exactly the replay rows, in native order, except `unsent`. That table may
    /// hold any subset of its replay rows, because a stock `fossil push` or `fossil
    /// sync` that sends nothing deletes them. Every receive record after the shared
    /// root's must belong to one check-in or one issue.
    ///
    /// The tables of artifacts, `blob`, `private` and `unsent`, and the tables
    /// `filename` and `rcvfrom` are read in pages. The replay of the history names a
    /// file artifact exactly when an `mlink` row names it, because the first check-in
    /// that names a file artifact has it new or changed against its parent. So once
    /// `mlink` equals replay, an artifact is a file of the history when an `mlink` row
    /// names it. The first use of each name in `mlink` likewise gives the order of the
    /// IDs of `filename`.
    /// # Arguments
    /// * `tables` - The facts of the check-ins.
    /// * `admitted` - Every admitted issue, in receipt order, and the first difference
    ///   in the `event` and `tagxref` rows of the issues.
    /// * `width` - The parser input ceiling, which bounds each row.
    /// * `work` - Shared operation allowance.
    /// # Returns
    /// Success only when every table equals replay.
    /// # Errors
    /// Rejects foreign, missing or divergent rows, unexplained receipts and exhausted limits.
    pub(super) async fn expect_shared_tables(
        &mut self,
        tables: SharedTables,
        admitted: &AdmittedIssues,
        width: usize,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        let differs = || StorageError::state(DIFFERS);
        let issues = admitted.facts.as_slice();
        let shared = Value::Integer(tables.shared_rid);
        let n = tables.replay.checkins.len();
        let extra = issues.len();
        // Each record carrier has one `event` row, and no tag.
        let carriers = admitted.records.len();
        let mut checkins: Vec<i64> = tables.replay.checkins.iter().map(|(rid, _)| *rid).collect();
        checkins.sort_unstable();
        let issue_rids = admitted.owned_rids();
        distinct_owners(&checkins, &issue_rids)?;
        let plink = self
            .count_rows("SELECT count(*) FROM plink NOT INDEXED", vec![], work)
            .await?;
        if plink != tables.replay.plink.saturating_add(tables.wiki.plink) {
            return Err(differs());
        }
        work.count_comparison();
        let mlink = self
            .count_rows("SELECT count(*) FROM mlink NOT INDEXED", vec![], work)
            .await?;
        if mlink != tables.replay.mlink {
            return Err(differs());
        }
        work.count_comparison();
        let cherrypick = self
            .count_rows("SELECT count(*) FROM cherrypick", vec![], work)
            .await?;
        if cherrypick != tables.replay.cherrypick {
            return Err(differs());
        }
        work.count_comparison();
        // Admission compared the `event` and `tagxref` rows of each issue.
        if let Some(error) = &admitted.rows {
            return Err(error.clone());
        }
        let events = self
            .count_rows(
                "SELECT count(*) FROM event NOT INDEXED WHERE objid IS NOT ?1",
                vec![shared.clone()],
                work,
            )
            .await?;
        let controls = &tables.controls;
        let wiki = &tables.wiki;
        let is_wiki = |rid: i64| wiki.rids.binary_search(&rid).is_ok();
        if events
            != n.saturating_add(extra)
                .saturating_add(carriers)
                .saturating_add(controls.rids.len())
                .saturating_add(wiki.rids.len())
        {
            return Err(differs());
        }
        work.count_comparison();
        // Tag rows 1..12 and the root's two xrefs of `branch` and `sym-trunk` are
        // authenticated before this call. A tag of the root that a control artifact
        // sets is one of its targets.
        let tagxref = self
            .count_rows(
                "SELECT count(*) FROM tagxref NOT INDEXED WHERE rid IS NOT ?1 OR tagid NOT IN(8,12)",
                vec![shared.clone()],
                work,
            )
            .await?;
        if tagxref
            != tables
                .replay
                .tagxref
                .saturating_add(extra)
                .saturating_add(tables.clusters.rids.len())
                .saturating_add(controls.targets)
                .saturating_add(wiki.rids.len())
            || tables.replay.branch_tag.unwrap_or(0) != tables.branch_tag
        {
            return Err(differs());
        }
        work.count_comparison();
        let tags = bounded_rows(
            self,
            "SELECT tagid,tagname FROM tag WHERE tagid>12 ORDER BY tagid",
            vec![],
            tables.tags.len().max(extra.saturating_add(1)),
            width,
            work,
        )
        .await?;
        if !tags_match(&tags, &tables.tags, &tables.tag_groups) {
            return Err(differs());
        }
        work.count_comparison();
        let stock_receipts: BTreeSet<i64> = tables
            .replay
            .foreign
            .iter()
            .map(|(_, receipt)| *receipt)
            .collect();
        self.expect_filenames(&stock_receipts, width, work).await?;
        work.count_comparison();
        if bounded_rows(
            self,
            "SELECT rid FROM leaf ORDER BY rid",
            vec![],
            tables.leaves.len().saturating_add(1),
            64,
            work,
        )
        .await?
            != tables.leaves
        {
            return Err(differs());
        }
        work.count_comparison();
        let issue_rows: BTreeMap<i64, (&str, i64)> = admitted.named();
        let member = |rid: i64, file: &Value| {
            rid == tables.shared_rid
                || checkins.binary_search(&rid).is_ok()
                || issue_rids.binary_search(&rid).is_ok()
                || controls.rids.binary_search(&rid).is_ok()
                || is_wiki(rid)
                || *file == Value::Integer(1)
        };
        // Each artifact that replay names exists, because the walk read each check-in
        // and the row of each file, and admission read each issue and the shared root.
        // So the table equals replay when each row is a member. The root is public, each
        // issue is private, and each check-in and file is public on the shared line and
        // private on the private line. Each public artifact is in `unclustered` and has
        // a receipt, and no private one is or has, except as the checks below allow for
        // clusters, stock artifacts and a private file that a stock check-in made public.
        let clusters = &tables.clusters;
        let cluster = |rid: i64| clusters.rids.binary_search(&rid).is_ok();
        let mut foreign_rids: Vec<i64> = tables
            .replay
            .foreign
            .iter()
            .map(|(rid, _)| *rid)
            .chain(controls.foreign.iter().map(|(rid, _)| *rid))
            .chain(wiki.rids.iter().copied())
            .collect();
        foreign_rids.sort_unstable();
        // A push of stock Fossil can take several round trips, each with its own
        // receive record, so a file can arrive in a record before its check-in.
        let mut stock_files: BTreeSet<i64> = BTreeSet::new();
        let private_checkins = &tables.replay.private;
        let expect_private = |rid: i64, public_file: bool| {
            rid != tables.shared_rid
                && !cluster(rid)
                && controls.public.binary_search(&rid).is_err()
                && !is_wiki(rid)
                && (issue_rids.binary_search(&rid).is_ok()
                    || controls.rids.binary_search(&rid).is_ok()
                    || private_checkins.binary_search(&rid).is_ok()
                    || (checkins.binary_search(&rid).is_err() && !public_file))
        };
        let mut after = None;
        let mut unclustered_blobs = 0_usize;
        let mut private_blobs = 0_usize;
        let mut cluster_names = 0_usize;
        loop {
            let (rows, last) = self
                .page(
                    "SELECT b.rid,b.uuid,b.rcvid,EXISTS(SELECT 1 FROM mlink m WHERE m.fid=b.rid AND m.fid<>0),EXISTS(SELECT 1 FROM mlink m WHERE m.fid=b.rid AND m.fid<>0 AND NOT EXISTS(SELECT 1 FROM private p WHERE p.rid=m.mid)),EXISTS(SELECT 1 FROM private p WHERE p.rid=b.rid),EXISTS(SELECT 1 FROM unclustered u WHERE u.rid=b.rid),EXISTS(SELECT 1 FROM g_public_receipt r WHERE r.native_hash=b.uuid),coalesce((SELECT min(c.rcvid) FROM mlink m JOIN blob c ON c.rid=m.mid WHERE m.fid=b.rid AND m.fid<>0 AND NOT EXISTS(SELECT 1 FROM private p WHERE p.rid=m.mid) AND NOT EXISTS(SELECT 1 FROM g_public_receipt r WHERE r.native_hash=c.uuid AND r.supporting_root=c.uuid)),0),EXISTS(SELECT 1 FROM g_receive g WHERE g.rcvid=b.rcvid) FROM blob b",
                    "b.rid",
                    after,
                    width,
                    work,
                )
                .await?;
            for row in &rows {
                let [
                    Value::Integer(rid),
                    Value::Text(uuid),
                    Value::Integer(rcvid),
                    file,
                    Value::Integer(public_file),
                    Value::Integer(private),
                    Value::Integer(unclustered),
                    Value::Integer(receipt),
                    Value::Integer(foreign_holder),
                    Value::Integer(own_record),
                ] = row.as_slice()
                else {
                    return Err(differs());
                };
                let private = *private == 1;
                let unclustered = *unclustered == 1;
                // A public artifact that stock Fossil added has no receipt: a check-in or
                // a control artifact of stock Fossil, or a file that a push or a commit of
                // stock Fossil brought. `refuse_exposed` refused one under a receive
                // record of Gossil before the walk.
                let foreign_artifact = foreign_rids.binary_search(rid).is_ok();
                // A private file of Gossil whose bytes a check-in of stock Fossil also
                // holds: Fossil's crosslink took it out of `private` and did not put it
                // in `unclustered`. Rule 5 of `refuse_exposed` refused each such file
                // before the walk but the empty file, whose bytes show nothing.
                let made_public =
                    !private && *receipt == 0 && *foreign_holder > 0 && *own_record == 1;
                if !private && *receipt == 0 && *foreign_holder > 0 && !made_public {
                    stock_files.insert(*rcvid);
                }
                let unreceipted = foreign_artifact || *foreign_holder > 0;
                // A cluster takes the artifacts that it names out of `unclustered`. It
                // names no private artifact, and it has no receipt of publication.
                let in_cluster = clusters.names.contains(uuid);
                if private != expect_private(*rid, *public_file == 1)
                    || (private && (unclustered || in_cluster))
                    || (!private && !unclustered && !in_cluster && !made_public)
                    || ((*receipt == 1) == (private || cluster(*rid))
                        && !(unreceipted && *receipt == 0 && !private))
                {
                    return Err(differs());
                }
                private_blobs += usize::from(private);
                unclustered_blobs += usize::from(unclustered);
                cluster_names += usize::from(in_cluster);
                // The walk found each check-in and file by its name. The root and the
                // issues are checked here, by name and receipt.
                let named = match issue_rows.get(rid) {
                    _ if *rid == tables.shared_rid => {
                        (uuid.as_str(), *rcvid)
                            == (tables.shared_hash.as_str(), tables.shared_receipt)
                    }
                    Some(fact) => (uuid.as_str(), *rcvid) == *fact,
                    None => true,
                };
                if !named || !(member(*rid, file) || cluster(*rid)) {
                    return Err(differs());
                }
            }
            if last.is_none() {
                break;
            }
            after = last;
        }
        // Each row of `private` and of `unclustered` names a blob that the pages above
        // saw with its flag, so the counts show a row that names no blob. Each name in a
        // cluster is a public blob that the pages saw.
        let private = self
            .count_rows("SELECT count(*) FROM private NOT INDEXED", vec![], work)
            .await?;
        let unclustered = self
            .count_rows("SELECT count(*) FROM unclustered NOT INDEXED", vec![], work)
            .await?;
        if private != private_blobs
            || unclustered != unclustered_blobs
            || cluster_names != clusters.names.len()
        {
            return Err(differs());
        }
        work.count_comparison();
        work.count_comparison();
        // Each receipt names a public artifact: a public check-in itself, or a file
        // that the check-in brought, which has an `mlink` row of that check-in. The
        // check-in of a file receipt has its own receipt, because Gossil writes both in
        // one commit, so a check-in of Gossil whose own receipt is gone does not pass
        // as one of stock Fossil.
        let receipts = self
            .count_rows(
                "SELECT count(*) FROM g_public_receipt NOT INDEXED",
                vec![],
                work,
            )
            .await?;
        let valid = self
            .count_rows(
                "SELECT count(*) FROM g_public_receipt r JOIN blob h ON h.uuid=r.native_hash JOIN blob s ON s.uuid=r.supporting_root WHERE r.validation_class='local-explicit-publication' AND NOT EXISTS(SELECT 1 FROM private p WHERE p.rid=h.rid) AND NOT EXISTS(SELECT 1 FROM private p WHERE p.rid=s.rid) AND EXISTS(SELECT 1 FROM event e WHERE e.objid=s.rid AND e.type IN('ci','g')) AND (h.rid=s.rid OR EXISTS(SELECT 1 FROM mlink m WHERE m.mid=s.rid AND m.fid=h.rid)) AND EXISTS(SELECT 1 FROM g_public_receipt o WHERE o.native_hash=r.supporting_root AND o.supporting_root=r.supporting_root)",
                vec![],
                work,
            )
            .await?;
        if receipts != valid {
            return Err(differs());
        }
        work.count_comparison();
        // A stock `fossil push` or `fossil sync` that sends nothing deletes the rows of
        // `unsent`, so the table may hold any subset of the replay rows. Those rows are
        // each check-in and each file artifact that is new or changed in a check-in.
        let mut after = None;
        loop {
            let (rows, last) = self
                .page(
                    "SELECT u.rid,EXISTS(SELECT 1 FROM mlink m WHERE m.fid=u.rid AND m.fid<>0 AND m.isaux=0) FROM unsent u",
                    "u.rid",
                    after,
                    64,
                    work,
                )
                .await?;
            for row in &rows {
                let (rid, file) = rid_and_flag(row)?;
                if checkins.binary_search(rid).is_err()
                    && *file != Value::Integer(1)
                    && !cluster(*rid)
                    && controls.rids.binary_search(rid).is_err()
                    && !is_wiki(*rid)
                {
                    return Err(differs());
                }
            }
            if last.is_none() {
                break;
            }
            after = last;
        }
        work.count_comparison();
        // A private check-in shares the receipt of its included S when one shared commit
        // wrote both, and the walk checked each such pair.
        let paired: BTreeSet<i64> = tables
            .replay
            .checkins
            .iter()
            .map(|(_, receipt)| *receipt)
            .collect();
        // Stock `fossil uv add` and `fossil uv sync` store unversioned files, each with
        // the receive record of the command that wrote it. Gossil reads no such file.
        let unversioned: Vec<i64> = bounded_rows(
            self,
            "SELECT DISTINCT rcvid FROM unversioned WHERE rcvid IS NOT NULL ORDER BY rcvid",
            vec![],
            width.max(1),
            width,
            work,
        )
        .await?
        .iter()
        .map(|row| match row.as_slice() {
            [Value::Integer(rcvid)] => Ok(*rcvid),
            _ => Err(differs()),
        })
        .collect::<Result<_, _>>()?;
        let owners: Vec<i64> = paired
            .into_iter()
            .chain(unversioned.iter().copied())
            .chain(admitted.receipts())
            .chain(clusters.receipts.iter().copied())
            .chain(controls.receipts.iter().copied())
            .chain(wiki.foreign.iter().map(|(_, receipt)| *receipt))
            .chain(stock_files.iter().copied())
            .collect();
        // Stock Fossil writes the receive record of a push or of its own commit, so
        // those records need not be the local records of Gossil.
        let mut stock: Vec<i64> = clusters
            .receipts
            .iter()
            .copied()
            .chain(tables.replay.foreign.iter().map(|(_, receipt)| *receipt))
            .chain(controls.foreign.iter().map(|(_, receipt)| *receipt))
            .chain(controls.private_receipts.iter().copied())
            .chain(wiki.foreign.iter().map(|(_, receipt)| *receipt))
            .chain(unversioned.iter().copied())
            .chain(stock_files.iter().copied())
            .collect();
        stock.sort_unstable();
        stock.dedup();
        self.expect_receipts(tables.shared_receipt, owners, &stock, work)
            .await
    }

    /// Check that the IDs of `filename` follow the first use of each name in the history.
    ///
    /// Replay gives the next ID to each name at its first check-in, and in path order
    /// inside that check-in. The first check-in of a name is the one with the earliest
    /// receipt among the `mlink` rows of the name. So the IDs must run from 1 without a
    /// gap, and the receipt and the name of each must come after those of the one
    /// before. Within one receive record of stock Fossil, the names may take any order,
    /// because Fossil names them in the order that it crosslinks the check-ins. Every
    /// name of the history has a row, because each expected `mlink` row names one.
    /// The unique index of `filename` keeps each name to one row, and the
    /// integrity check before the proof refuses that index when it no longer matches
    /// its table.
    /// # Arguments
    /// * `stock` - The receive records of the check-ins of stock Fossil.
    /// * `width` - The ceiling of the bytes of one row.
    /// * `work` - The ledger of the operation.
    /// # Returns
    /// Success when the IDs follow the first uses.
    /// # Errors
    /// Refuses a gap, a name that no `mlink` row names, a name out of order and SQL
    /// failures.
    async fn expect_filenames(
        &mut self,
        stock: &BTreeSet<i64>,
        width: usize,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        let mut after = None;
        let mut previous: Option<(i64, String)> = None;
        let mut next = 1_i64;
        loop {
            let (rows, last) = self
                .page(
                    "SELECT f.fnid,f.name,(SELECT min(b.rcvid) FROM mlink m JOIN blob b ON b.rid=m.mid WHERE m.fnid=f.fnid) FROM filename f",
                    "f.fnid",
                    after,
                    width,
                    work,
                )
                .await?;
            for row in rows {
                let mut row = row.into_iter();
                let (
                    Some(Value::Integer(fnid)),
                    Some(Value::Text(name)),
                    Some(Value::Integer(first)),
                ) = (row.next(), row.next(), row.next())
                else {
                    return Err(StorageError::state(DIFFERS));
                };
                // Fossil names the new files of one receive in the order that it
                // crosslinks the check-ins, which the rows do not record.
                let ordered = previous.as_ref().is_none_or(|(receipt, prior)| {
                    (*receipt, prior.as_str()) < (first, name.as_str())
                        || (*receipt == first && stock.contains(&first))
                });
                if fnid != next || !ordered {
                    return Err(StorageError::state(DIFFERS));
                }
                next += 1;
                previous = Some((first, name));
            }
            if last.is_none() {
                return Ok(());
            }
            after = last;
        }
    }

    /// Check every receive record against the receipts that the artifacts own.
    ///
    /// The first record is the shared root's. Each later one belongs to a check-in, an
    /// issue, a cluster or an artifact of stock Fossil, with no gap. Only a record of
    /// stock Fossil may own more than one of them. Each record is a local record,
    /// except a record of stock Fossil. The records are read in pages.
    /// # Arguments
    /// * `root_receipt` - The receipt of the shared root.
    /// * `owners` - The receipt of each owner, in any order.
    /// * `foreign` - The records that stock Fossil wrote, sorted. They hold clusters,
    ///   check-ins, control artifacts, wiki pages, unversioned files and the files of
    ///   stock check-ins, and need not be local records.
    /// * `work` - The ledger of the operation.
    /// # Returns
    /// Success when every record is explained.
    /// # Errors
    /// Refuses a row over 128 bytes, an unexplained or missing receipt, a wrong root
    /// record, a record that is not local and SQL failures.
    async fn expect_receipts(
        &mut self,
        root_receipt: i64,
        mut owners: Vec<i64>,
        foreign: &[i64],
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        owners.sort_unstable();
        // One push of stock Fossil can bring check-ins and control artifacts under one
        // receive record.
        owners.dedup_by(|a, b| a == b && foreign.binary_search(a).is_ok());
        let mut after = None;
        let (mut count, mut policy) = (0_usize, None);
        loop {
            let (rows, last) = self
                .page(
                    "SELECT rcvid,uid,typeof(mtime),nonce,ipaddr,datetime(mtime) IS NOT NULL FROM rcvfrom",
                    "rcvid",
                    after,
                    128,
                    work,
                )
                .await?;
            for row in &rows {
                let stock = count > 0
                    && matches!(row.first(), Some(Value::Integer(id)) if foreign.binary_search(id).is_ok());
                if policy.is_none()
                    && !stock
                    && let Err(error) = receipt_policy(row, count, root_receipt)
                {
                    policy = Some(error);
                }
                count += 1;
            }
            if last.is_none() {
                break;
            }
            after = last;
        }
        receipt_count(count, root_receipt, &owners)?;
        policy.map_or(Ok(()), Err)
    }
}

/// Turn the result of one comparison of the walk into a recorded difference.
///
/// A provider failure latches the transaction, so it fails at once. A row over its
/// ceiling or a row that differs waits, as a difference.
/// # Arguments
/// * `latched` - True when the transaction latched a provider failure.
/// * `replay` - The replay.
/// * `result` - True when the rows match, or the refusal of the read.
/// # Returns
/// Success, unless the transaction latched a failure.
/// # Errors
/// Refuses a latched provider failure.
fn settle(
    latched: bool,
    replay: &mut Replay,
    result: Result<bool, StorageError>,
) -> Result<(), StorageError> {
    match result {
        Ok(true) => Ok(()),
        Ok(false) => {
            replay.differ(StorageError::state(DIFFERS));
            Ok(())
        }
        Err(error) if latched => Err(error),
        Err(error) => {
            replay.differ(error);
            Ok(())
        }
    }
}

/// Read the integer key in the first column of a row of a page.
/// # Arguments
/// * `row` - The row.
/// # Returns
/// The key.
/// # Errors
/// Refuses a key that is not an integer.
fn integer_key(row: &[Value]) -> Result<i64, StorageError> {
    match row.first() {
        Some(Value::Integer(key)) => Ok(*key),
        _ => Err(StorageError::state(DIFFERS)),
    }
}

/// Read a row of RID and flag, from the pages of `private` and `unsent`.
/// # Arguments
/// * `row` - The row.
/// # Returns
/// The RID and the flag.
/// # Errors
/// Refuses a row of another shape.
fn rid_and_flag(row: &[Value]) -> Result<(&i64, &Value), StorageError> {
    match row {
        [Value::Integer(rid), flag] => Ok((rid, flag)),
        _ => Err(StorageError::state(DIFFERS)),
    }
}

/// Check that no issue artifact is also a check-in.
/// # Arguments
/// * `checkins` - The RIDs of the check-ins, sorted.
/// * `issues` - The RIDs of the issues.
/// # Returns
/// Success when the two sets share no RID.
/// # Errors
/// Refuses a RID in both sets.
fn distinct_owners(checkins: &[i64], issues: &[i64]) -> Result<(), StorageError> {
    if issues.iter().any(|rid| checkins.binary_search(rid).is_ok()) {
        return Err(StorageError::state(DIFFERS));
    }
    Ok(())
}

/// Check that the receive records are the root's and one for each owner, with no gap.
/// # Arguments
/// * `count` - The count of records.
/// * `root_receipt` - The receipt of the shared root.
/// * `owners` - The receipt of each check-in and issue, sorted.
/// # Returns
/// Success when the owners take the receipts after the root's, one each.
/// # Errors
/// Refuses a missing, shared or extra receipt.
fn receipt_count(count: usize, root_receipt: i64, owners: &[i64]) -> Result<(), StorageError> {
    if count != owners.len() + 1
        || owners
            .iter()
            .zip(root_receipt + 1..)
            .any(|(owner, expected)| *owner != expected)
    {
        return Err(StorageError::state("recording unexplained receipt"));
    }
    Ok(())
}

/// Check one receive record at its index, after the count of records is known.
/// # Arguments
/// * `row` - The record, with rcvid, uid, type of mtime, nonce, ipaddr and whether mtime is a date.
/// * `index` - Its index in receipt order.
/// * `root_receipt` - The receipt of the shared root.
/// # Returns
/// Success for the root record at index 0 and a local record at its receipt after it.
/// # Errors
/// Refuses a wrong root record and a record that is not local.
fn receipt_policy(row: &[Value], index: usize, root_receipt: i64) -> Result<(), StorageError> {
    if index == 0 {
        if !matches!(row.first(), Some(Value::Integer(id)) if *id == root_receipt) {
            return Err(StorageError::state("recording root receipt"));
        }
        return Ok(());
    }
    if !matches!(row,[Value::Integer(id),Value::Integer(0),Value::Text(kind),Value::Null,Value::Null,Value::Integer(1)] if *id==root_receipt+index as i64 && (kind=="real" || kind=="integer"))
    {
        return Err(StorageError::state("recording local receipt policy"));
    }
    Ok(())
}

#[cfg(test)]
/// Check the first uses, the order of the failures and the receive records.
mod controls {
    use super::*;

    #[test]
    /// A check-in event admits each of its two dates within a millisecond of the D card,
    /// as `fossil test-crosslink` writes them, and refuses a farther date or another
    /// column.
    fn a_check_in_event_admits_the_dates_of_fossil() {
        let julian = 2_461_375.877_777_777_6;
        let date = Value::Real(julian);
        let (actor, comment) = (Card::of("me").unwrap(), Card::of("c").unwrap());
        let row = |mtime: f64, omtime: f64, user: &str| {
            vec![
                Value::Text("ci".into()),
                Value::Real(mtime),
                Value::Integer(10),
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Text(user.into()),
                Value::Null,
                Value::Text("c".into()),
                Value::Null,
                Value::Real(omtime),
            ]
        };
        let nulls = [Value::Null, Value::Null];
        let fossil = 2_461_375.877_777_778;
        let matches =
            |row: &[Value]| event_matches(row, 10, (&date, julian), &actor, &comment, &nulls);
        assert!(matches(&row(julian, julian, "me")));
        assert!(matches(&row(fossil, fossil, "me")));
        assert!(!matches(&row(julian + 2.0e-8, julian, "me")));
        assert!(!matches(&row(julian, julian + 2.0e-8, "me")));
        assert!(!matches(&row(fossil, fossil, "you")));
    }

    /// Refuse a result unless it fails with the message.
    /// # Arguments
    /// * `result` - The result.
    /// * `message` - The expected refusal.
    /// # Panics
    /// Panics on success or on another message.
    fn refuses<T: std::fmt::Debug>(result: Result<T, StorageError>, message: &str) {
        let error = result.expect_err(message);
        assert!(error.to_string().contains(message), "{error} / {message}");
    }

    /// Start a replay whose shared root has RID 1 and receipt 1.
    /// # Returns
    /// The empty replay.
    fn fresh() -> Replay {
        let shared = RecordedCommit {
            rid: 1,
            hash: String::new(),
            date: vec![],
            julian: 0.0,
            receipt: 1,
            files: vec![],
            parents: vec![],
        };
        Replay::new(&shared, "branch", 1024)
    }

    /// A check-in of a test, with its RID, its receipt and the RID and receipt of each
    /// file.
    type Checkin<'a> = (i64, i64, &'a [(i64, i64)]);

    /// Replay check-ins newest first, each with its RID, its receipt and the RID and
    /// receipt of each file, and finish.
    /// # Arguments
    /// * `checkins` - The check-ins, newest first.
    /// # Returns
    /// The result of the replay.
    fn walk(checkins: &[Checkin<'_>]) -> Result<ReplayFacts, StorageError> {
        let mut replay = fresh();
        for (rid, receipt, files) in checkins {
            replay.checkins.push((*rid, *receipt));
            for (file, file_receipt) in *files {
                replay.use_file(*file, *file_receipt, *receipt);
            }
        }
        replay.finish(&[], &[])
    }

    /// The first use of each file must own its receipt, and each later use must come
    /// after it, as when the earlier proof replayed oldest first.
    #[test]
    fn first_use_follows_the_oldest_use() {
        // New in its check-in, kept by a later one, the shared root, an older manifest.
        walk(&[(3, 3, &[(10, 2)]), (2, 2, &[(10, 2)])]).unwrap();
        walk(&[(2, 2, &[(1, 1)])]).unwrap();
        walk(&[(3, 3, &[(2, 2)]), (2, 2, &[])]).unwrap();
        // Older than the oldest use, newer than a use, or the receipt of an issue.
        refuses(walk(&[(2, 2, &[(10, 1)])]), FIRST_USE);
        refuses(walk(&[(3, 3, &[(10, 3)]), (2, 2, &[(10, 3)])]), FIRST_USE);
        refuses(walk(&[(3, 3, &[(10, 2)])]), FIRST_USE);
        // A file that an older check-in left out and a newer one names again.
        walk(&[(4, 4, &[(10, 2)]), (3, 3, &[]), (2, 2, &[(10, 2)])]).unwrap();
    }

    /// A file whose bytes are those of a cluster or an issue keeps the older receipt of
    /// that artifact, and the proof admits that receipt only for a cluster or an issue.
    #[test]
    fn a_file_may_reuse_a_cluster_or_an_issue() {
        let replay = |clusters: &[i64], issues: &[i64]| {
            let mut replay = fresh();
            replay.checkins.push((3, 3));
            replay.use_file(10, 2, 3);
            replay.finish(clusters, issues)
        };
        replay(&[10], &[]).unwrap();
        replay(&[4, 10, 11], &[]).unwrap();
        replay(&[], &[10]).unwrap();
        replay(&[4], &[5, 10, 11]).unwrap();
        refuses(replay(&[], &[]), FIRST_USE);
        refuses(replay(&[11], &[]), FIRST_USE);
        refuses(replay(&[], &[11]), FIRST_USE);
    }

    /// A late file artifact fails at its oldest use.
    #[test]
    fn a_late_file_fails_at_its_oldest_use() {
        refuses(walk(&[(3, 3, &[(10, 4)]), (2, 2, &[(10, 4)])]), FIRST_USE);
    }

    /// A user or comment that is not UTF-8 is noted with its rank, and gives no card.
    #[test]
    fn a_card_that_is_not_utf8_is_noted() {
        let mut replay = fresh();
        assert!(replay.card(2, 1, b"Owner").unwrap().is_some());
        assert!(replay.card(2, 2, b"\xff").unwrap().is_none());
        assert!(replay.card(2, 1, b"\xfe").unwrap().is_none());
        refuses(replay.finish(&[], &[]), "recording actor UTF-8");
        let mut replay = fresh();
        assert!(replay.card(3, 2, b"\xff").unwrap().is_none());
        refuses(replay.finish(&[], &[]), "recording comment UTF-8");
    }

    /// A match passes, a difference or a refused read waits, and a latched failure
    /// fails at once.
    #[test]
    fn a_comparison_waits_unless_the_transaction_failed() {
        let mut replay = fresh();
        settle(false, &mut replay, Ok(true)).unwrap();
        assert!(replay.differs.is_none());
        settle(false, &mut replay, Err(StorageError::state("ceiling"))).unwrap();
        settle(false, &mut replay, Ok(false)).unwrap();
        refuses(
            settle(true, &mut replay, Err(StorageError::state("latched"))),
            "latched",
        );
        refuses(replay.finish(&[], &[]), "ceiling");
        let mut replay = fresh();
        settle(false, &mut replay, Ok(false)).unwrap();
        refuses(replay.finish(&[], &[]), DIFFERS);
    }

    /// The rows of a page must have the shapes that the proof reads.
    #[test]
    fn rows_of_another_shape_are_refused() {
        assert_eq!(integer_key(&[Value::Integer(7)]).unwrap(), 7);
        refuses(integer_key(&[Value::Text("7".into())]), DIFFERS);
        refuses(integer_key(&[]), DIFFERS);
        let row = [Value::Integer(5), Value::Integer(1)];
        assert_eq!(rid_and_flag(&row).unwrap(), (&5, &Value::Integer(1)));
        refuses(rid_and_flag(&[Value::Null, Value::Integer(1)]), DIFFERS);
        distinct_owners(&[2, 4], &[3, 5]).unwrap();
        refuses(distinct_owners(&[2, 4], &[5, 4]), DIFFERS);
    }

    /// The failure of the oldest check-in comes first, and in one check-in a file
    /// comes before the user and the user before the comment.
    #[test]
    fn the_oldest_failure_comes_first() {
        let mut replay = fresh();
        replay.note(3, 0, StorageError::state("third"));
        replay.note(2, 2, StorageError::state("comment"));
        replay.note(2, 1, StorageError::state("actor"));
        replay.note(4, 0, StorageError::state("fourth"));
        replay.differ(StorageError::state("table"));
        refuses(replay.finish(&[], &[]), "actor");
        let mut replay = fresh();
        replay.differ(StorageError::state("first table"));
        replay.differ(StorageError::state("second table"));
        refuses(replay.finish(&[], &[]), "first table");
    }

    /// The receive records are the root's, then one local record for each owner.
    #[test]
    fn receipts_are_exact() {
        let root = vec![Value::Integer(1)];
        let local = vec![
            Value::Integer(2),
            Value::Integer(0),
            Value::Text("real".into()),
            Value::Null,
            Value::Null,
            Value::Integer(1),
        ];
        receipt_count(2, 1, &[2]).unwrap();
        receipt_count(1, 1, &[]).unwrap();
        receipt_policy(&root, 0, 1).unwrap();
        receipt_policy(&local, 1, 1).unwrap();
        // Two owners of one receipt, or an owner past the last receipt, leave one unexplained.
        for owners in [&[2, 2][..], &[2, 4], &[3]] {
            refuses(
                receipt_count(owners.len() + 1, 1, owners),
                "recording unexplained receipt",
            );
        }
        refuses(receipt_count(0, 1, &[]), "recording unexplained receipt");
        refuses(
            receipt_policy(&[Value::Integer(2)], 0, 1),
            "recording root receipt",
        );
        for (index, value) in [
            (0, Value::Integer(3)),
            (1, Value::Integer(1)),
            (2, Value::Text("text".into())),
            (3, Value::Text("nonce".into())),
            (4, Value::Text("ip".into())),
            (5, Value::Integer(0)),
        ] {
            let mut row = local.clone();
            row[index] = value;
            refuses(receipt_policy(&row, 1, 1), "recording local receipt policy");
        }
        let mut integer_time = local;
        integer_time[2] = Value::Text("integer".into());
        receipt_policy(&integer_time, 1, 1).unwrap();
    }

    /// The `mlink` rows of a check-in match when each row names the path of one
    /// expected row, once.
    #[test]
    fn links_match_by_path() {
        let file = |path: &str, rid| RecordedFile {
            path: path.into(),
            hash: String::new(),
            rid,
            mode: 0,
        };
        let commit = |rid, files| RecordedCommit {
            rid,
            hash: String::new(),
            date: vec![],
            julian: 0.0,
            receipt: rid,
            files,
            parents: vec![],
        };
        let root = commit(1, vec![]);
        let parent = commit(2, vec![file("a", 10), file("b", 11)]);
        let child = commit(3, vec![file("a", 12), file("c", 11)]);
        let links = expected_links(&child, &parent, Some(&root), &[], 0);
        let row = |values: [i64; 8], name: &str| {
            let mut row: Vec<Value> = values.into_iter().map(Value::Integer).collect();
            row.push(Value::Text(name.into()));
            row.push(Value::Null);
            row
        };
        let rows = vec![
            row([3, 12, 2, 10, 1, 0, 0, 0], "a"),
            row([3, 12, 1, 0, 1, 0, 0, 1], "a"),
            row([3, 0, 2, 11, 2, 0, 0, 0], "b"),
            row([3, 11, 2, 0, 3, 0, 0, 0], "c"),
            row([3, 11, 1, 0, 3, 0, 0, 1], "c"),
        ];
        assert!(links_match(&rows, &links));
        let mut twice = rows.clone();
        twice[4] = twice[3].clone();
        assert!(!links_match(&twice, &links));
        let mut renamed = rows.clone();
        renamed[2][8] = Value::Text("c".into());
        assert!(!links_match(&renamed, &links));
        let mut nameless = rows.clone();
        nameless[0][8] = Value::Null;
        assert!(!links_match(&nameless, &links));
        assert!(!links_match(&rows[1..], &links));
        // A file of the merge parent that the check-in removes against its primary
        // parent gets an aux row with no version, as `add_mlink` of Fossil gives it.
        let merge = commit(4, vec![file("b", 13)]);
        let links = expected_links(&child, &parent, Some(&merge), &[], 0);
        let removed: Vec<[i64; 6]> = links
            .iter()
            .filter(|link| link.path == "b")
            .map(|link| link.values)
            .collect();
        assert_eq!(removed, [[3, 0, 2, 11, 0, 0], [3, 0, 4, 13, 0, 0]]);
        assert_eq!(
            links
                .iter()
                .filter(|l| l.path == "b")
                .map(|l| l.isaux)
                .collect::<Vec<_>>(),
            [0, 1]
        );
    }
}
