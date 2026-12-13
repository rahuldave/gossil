//! Store an older artifact as a Fossil delta against a newer one, as `content_deltify`
//! of Fossil does.
//!
//! A commit stores each new version in full. Then [`WriteTransaction::deltify`] makes
//! the previous version of each changed file, and the parent manifest, a delta against
//! the new one. So the newest version of each file stays full. Each older version
//! is one delta away from the next newer one, as the chain reader and its cache
//! expect. [`WriteTransaction::prove_rewritten`] then reads each rewritten
//! artifact back through its chain before the transaction commits, as
//! `verify_before_commit` of Fossil does.
//!
//! ## Recommendations
//! Keep each rule of `content_deltify` in the order of Fossil, so that a repository of
//! Gossil stores the same deltas as Fossil for the same history.
use super::{Budget, Cache, NAME_ROW, SqlMeter, compression_failure, delta_failure};
use crate::compression::{self, BlobError};
use crate::storage::{StorageError, WriteTransaction};
use libsql::Value;
use std::collections::BTreeSet;

/// The fewest bytes of a target or a source that `content_deltify` of Fossil turns into
/// a delta. A smaller artifact stays full.
pub(in crate::storage) const DELTA_FLOOR: usize = 50;

/// The delta source of one RID, as `delta_source_rid` of Fossil reads it.
const SOURCE_ROW: &str = "SELECT srcid FROM delta WHERE rid=?1";
/// Whether one RID holds content and is not shunned: 1 when it does.
const AVAILABLE_ROW: &str = "SELECT b.size>=0 AND NOT EXISTS(SELECT 1 FROM shun s WHERE s.uuid=b.uuid) FROM blob b WHERE b.rid=?1";
/// Private membership of one RID.
const PRIVATE_ROW: &str = "SELECT 1 FROM private WHERE rid=?1";

/// What one call of [`WriteTransaction::deltify`] did, in the order of the checks of
/// `content_deltify` in Fossil.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::storage) enum Deltified {
    /// The target is now stored as a delta against the source.
    Made,
    /// The target is already a delta, so it stays as it is.
    AlreadyDelta,
    /// The target is missing, a phantom or shunned. Fossil skips a target that `content_is_available` refuses.
    Unavailable,
    /// The target holds fewer than [`DELTA_FLOOR`] bytes.
    TooSmall,
    /// The source is the target.
    SameArtifact,
    /// The source is private and the target is public. A sync would send the public
    /// artifact without its source, so Fossil never makes this delta.
    PrivateSource,
    /// The target is an ancestor of the source in the delta graph. The source is now
    /// stored in full, and no delta was made, as in Fossil. A later call can make it.
    Loop,
    /// The source holds fewer than [`DELTA_FLOOR`] bytes. Fossil checks this after
    /// the loop walk, so a later call for the same pair can still store the source in
    /// full.
    SmallSource,
    /// The delta holds 75 percent of the target or more, or its envelope is over the
    /// stored ceiling of one artifact, so the target stays full.
    NotSmaller,
}

impl Deltified {
    /// Tell whether a second call for the same pair in the same commit gives the same
    /// answer and changes nothing. That holds for a refusal that comes before the loop
    /// walk, because it depends only on the bytes, the privacy or the availability of
    /// the target and the source, and a commit changes none of them. A refusal after
    /// the walk can change, because a later delta can make the target an ancestor of
    /// the source, and then Fossil stores the source in full.
    /// # Returns
    /// True for [`Deltified::Unavailable`], [`Deltified::TooSmall`],
    /// [`Deltified::SameArtifact`] and [`Deltified::PrivateSource`].
    pub(in crate::storage) fn repeats(self) -> bool {
        matches!(
            self,
            Self::Unavailable | Self::TooSmall | Self::SameArtifact | Self::PrivateSource
        )
    }
}

/// Decode one row of [`SOURCE_ROW`].
/// # Arguments
/// * `rows` - Materialized rows of one RID.
/// # Returns
/// The source RID, or `None` for an artifact that is not a delta.
/// # Errors
/// Refuses a source that is not an integer.
fn source(rows: &[Vec<Value>]) -> Result<Option<i64>, StorageError> {
    match rows {
        [] => Ok(None),
        [row] => match row.as_slice() {
            [Value::Integer(source)] => Ok(Some(*source)),
            _ => Err(StorageError::state("corrupt delta baseline RID")),
        },
        _ => Err(StorageError::state("corrupt delta baseline RID")),
    }
}

/// Decode one row of [`NAME_ROW`] for an artifact that a commit deltifies.
/// # Arguments
/// * `rows` - Materialized rows of one RID.
/// # Returns
/// The native name.
/// # Errors
/// Refuses an absent row and a name that is not text.
fn name(rows: &[Vec<Value>]) -> Result<String, StorageError> {
    match rows {
        [row] => match row.as_slice() {
            [Value::Text(name)] => Ok(name.clone()),
            _ => Err(StorageError::state("corrupt native content row")),
        },
        _ => Err(StorageError::state("content unavailable")),
    }
}

/// Deltas that a commit made before its write transaction, keyed by the names of the
/// target and the source.
///
/// [`WriteTransaction::deltify_with`] takes a ready delta in place of the reads of the
/// target and the source, the encoder and the compressor. It still makes every check
/// of `content_deltify` that reads the tables, in the same order, so the outcome is
/// the one of [`WriteTransaction::deltify`].
pub(in crate::storage) trait ReadyDeltas {
    /// Give the sizes of the target and the source of a ready delta.
    /// # Arguments
    /// * `target` - The name of the older artifact.
    /// * `source` - The name of the newer artifact.
    /// # Returns
    /// The sizes in bytes, or `None` when no delta of the pair is ready.
    fn sizes(&self, target: &str, source: &str) -> Option<(usize, usize)>;

    /// Give the envelope of a ready delta.
    /// # Arguments
    /// * `target` - The name of the older artifact.
    /// * `source` - The name of the newer artifact.
    /// # Returns
    /// The envelope, or `None` when the delta holds 75 percent of the target or more,
    /// or its envelope is over the stored ceiling of one artifact.
    /// # Errors
    /// Refuses a ready delta that cannot be read back whole.
    fn envelope(&self, target: &str, source: &str) -> Result<Option<Vec<u8>>, StorageError>;
}

/// Make the delta that [`WriteTransaction::deltify`] stores for a target and its
/// source, with the same rules on the sizes.
/// # Arguments
/// * `source` - The bytes of the newer artifact.
/// * `target` - The bytes of the older artifact.
/// * `budget` - The operation's content budget, which gives the stored ceiling and is
///   charged for the tables of the encoder and the delta.
/// # Returns
/// The envelope, or `None` when the delta holds 75 percent of the target or more, or
/// its envelope is over the stored ceiling of one artifact.
/// # Errors
/// Refuses a failure of the encoder or of the compressor, and exhausted work.
pub(in crate::storage) fn delta_envelope(
    source: &[u8],
    target: &[u8],
    budget: &mut Budget,
) -> Result<Option<Vec<u8>>, StorageError> {
    // The two tables of the encoder hold half the source.
    budget.charge_decoded(source.len() / 2)?;
    let delta = crate::delta::create(source, target).map_err(delta_failure)?;
    budget.charge_decoded(delta.len())?;
    // Fossil keeps a delta smaller than 75 percent of the target, on the sizes
    // before compression; the sizes fit i32, so the products are exact.
    if delta.len() as u64 * 4 >= target.len() as u64 * 3 {
        return Ok(None);
    }
    pack(&delta, budget)
}

/// Pack bytes for a write within the stored ceiling of one artifact.
/// # Arguments
/// * `bytes` - The bytes to pack.
/// * `budget` - The operation's content budget.
/// # Returns
/// The envelope, or `None` when it is over the stored ceiling.
/// # Errors
/// Refuses every other compression failure.
pub(in crate::storage) fn pack(
    bytes: &[u8],
    budget: &Budget,
) -> Result<Option<Vec<u8>>, StorageError> {
    match compression::pack_bounded(bytes, -1, budget.packed_output_ceiling()) {
        Err(BlobError::Limit) => Ok(None),
        other => other.map(Some).map_err(compression_failure),
    }
}

impl WriteTransaction<'_> {
    /// Give the delta source of one RID.
    /// # Arguments
    /// * `rid` - The artifact.
    /// # Returns
    /// The source RID, or `None` for an artifact that is not a delta.
    /// # Errors
    /// Refuses a malformed row and SQL failures.
    async fn delta_source(&mut self, rid: i64) -> Result<Option<i64>, StorageError> {
        let rows = self
            .query_bound(SOURCE_ROW, vec![Value::Integer(rid)])
            .await?;
        source(&rows)
    }

    /// Tell whether one RID is private.
    /// # Arguments
    /// * `rid` - The artifact.
    /// # Returns
    /// True when `private` holds the RID.
    /// # Errors
    /// Refuses SQL failures.
    async fn is_private(&mut self, rid: i64) -> Result<bool, StorageError> {
        Ok(!self
            .query_bound(PRIVATE_ROW, vec![Value::Integer(rid)])
            .await?
            .is_empty())
    }

    /// Tell whether a target that is not a delta has content, as
    /// `content_is_available` of Fossil does for it.
    ///
    /// A missing row and a phantom have no content. The chain reader refuses a shunned
    /// artifact, so the commit treats one as having none and leaves it as it is.
    /// # Arguments
    /// * `rid` - The artifact, which has no delta row.
    /// # Returns
    /// True when the row holds content and is not shunned.
    /// # Errors
    /// Refuses SQL failures.
    async fn content_available(&mut self, rid: i64) -> Result<bool, StorageError> {
        let rows = self
            .query_bound(AVAILABLE_ROW, vec![Value::Integer(rid)])
            .await?;
        Ok(rows == [vec![Value::Integer(1)]])
    }

    /// Read the verified bytes of one RID through its chain.
    /// # Arguments
    /// * `rid` - The artifact.
    /// * `budget` - The operation's content budget.
    /// # Returns
    /// Its bytes, with every link checked.
    /// # Errors
    /// Refuses unavailable or corrupt content, a loop, exhausted work and SQL failures.
    async fn read_rid(&mut self, rid: i64, budget: &mut Budget) -> Result<Vec<u8>, StorageError> {
        let rows = self
            .query_bound(NAME_ROW, vec![Value::Integer(rid)])
            .await?;
        let name = name(&rows)?;
        self.read_chain(&name, budget, &mut SqlMeter::Unmetered)
            .await
    }

    /// Store one artifact in full again, as `content_undelta` of Fossil does.
    ///
    /// `make_public` and `gos v purge` call it. The purge stores in full each kept
    /// artifact whose delta source it removes.
    /// # Arguments
    /// * `rid` - An artifact that is a delta.
    /// * `budget` - The operation's content budget.
    /// * `rewritten` - The artifacts whose storage this commit changed.
    /// # Returns
    /// Success after the artifact is full, or with no change when its full envelope is
    /// over the stored ceiling of one artifact.
    /// # Errors
    /// Refuses unreadable content, exhausted work and SQL failures.
    pub(in crate::storage) async fn undelta(
        &mut self,
        rid: i64,
        budget: &mut Budget,
        rewritten: &mut BTreeSet<i64>,
    ) -> Result<(), StorageError> {
        let bytes = self.read_rid(rid, budget).await?;
        let Some(packed) = pack(&bytes, budget)? else {
            return Ok(());
        };
        // Free the full bytes before SQLite copies the envelope, so the peak holds the
        // envelope, its bound copy and the record, and not the full bytes too.
        let size = bytes.len() as i64;
        drop(bytes);
        budget.charge_stored(packed.len())?;
        self.execute_bound(
            "UPDATE blob SET content=?1,size=?2 WHERE rid=?3",
            vec![
                Value::Blob(packed),
                Value::Integer(size),
                Value::Integer(rid),
            ],
        )
        .await?;
        self.execute_bound("DELETE FROM delta WHERE rid=?1", vec![Value::Integer(rid)])
            .await?;
        rewritten.insert(rid);
        Ok(())
    }

    /// Store `rid` as a delta against `source`, by the rules of `content_deltify` of
    /// Fossil with one source and no force.
    ///
    /// The checks come in the order of Fossil. A target that is already a delta, or
    /// whose chain is not available, stays as it is. A target or a source of fewer than
    /// 50 bytes stays full. A public target takes no private source. When the target is
    /// an ancestor of the source in the delta graph, the source is stored in full and
    /// no delta is made in this call, so no loop can form. The delta, from
    /// [`crate::delta::create`], must hold less than 75 percent of the bytes of the
    /// target, the rule of Fossil on the sizes before compression.
    ///
    /// The call holds the target, the source, the two hash tables of the encoder (half
    /// the size of the source) and the delta. The target and the source are each
    /// under the output ceiling of one artifact, because the chain reader refuses a
    /// larger one.
    /// # Arguments
    /// * `rid` - The target, the older artifact.
    /// * `source` - The source, the newer artifact.
    /// * `budget` - The operation's content budget, which bounds each artifact.
    /// * `rewritten` - The artifacts whose storage this commit changed. The call adds
    ///   the target of a new delta and a source that it stores in full.
    /// # Returns
    /// What the call did.
    /// # Errors
    /// Returns an earlier latched failure, and latches unreadable or corrupt content, a
    /// loop, a failure of the encoder or the compressor, exhausted work and SQL failures.
    pub(in crate::storage) async fn deltify(
        &mut self,
        rid: i64,
        source: i64,
        budget: &mut Budget,
        rewritten: &mut BTreeSet<i64>,
    ) -> Result<Deltified, StorageError> {
        self.deltify_with(rid, source, budget, rewritten, None)
            .await
    }

    /// Store `rid` as a delta against `source`, as [`Self::deltify`] does, and take a
    /// delta that the commit made before its transaction when one is ready for the pair.
    ///
    /// A ready delta is keyed by the names of the target and the source. Each name
    /// fixes the bytes, so the delta is the one that [`delta_envelope`] makes from them
    /// now. The call makes every check that reads the tables, in the same order, and
    /// reads neither artifact. [`Self::prove_rewritten`] then reads the target back
    /// through the new delta.
    /// # Arguments
    /// * `rid` - The target, the older artifact.
    /// * `source` - The source, the newer artifact.
    /// * `budget` - The operation's content budget, which bounds each artifact.
    /// * `rewritten` - The artifacts whose storage this commit changed.
    /// * `ready` - The deltas that the commit made before its transaction.
    /// # Returns
    /// What the call did.
    /// # Errors
    /// The errors of [`Self::deltify`], and a ready delta that cannot be read back.
    pub(in crate::storage) async fn deltify_with(
        &mut self,
        rid: i64,
        source: i64,
        budget: &mut Budget,
        rewritten: &mut BTreeSet<i64>,
        ready: Option<&dyn ReadyDeltas>,
    ) -> Result<Deltified, StorageError> {
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        let result = async {
            if self.delta_source(rid).await?.is_some() {
                return Ok(Deltified::AlreadyDelta);
            }
            if !self.content_available(rid).await? {
                return Ok(Deltified::Unavailable);
            }
            let ready = match ready {
                Some(ready) if source != rid => {
                    let target = self.query_bound(NAME_ROW, vec![Value::Integer(rid)]);
                    let target = name(&target.await?)?;
                    let newer = self.query_bound(NAME_ROW, vec![Value::Integer(source)]);
                    let newer = name(&newer.await?)?;
                    ready
                        .sizes(&target, &newer)
                        .map(|sizes| (ready, target, newer, sizes))
                }
                _ => None,
            };
            if let Some((ready, target, newer, (target_size, source_size))) = ready {
                return self
                    .deltify_ready(
                        rid,
                        source,
                        (target_size, source_size),
                        budget,
                        rewritten,
                        || ready.envelope(&target, &newer),
                    )
                    .await;
            }
            let data = self.read_rid(rid, budget).await?;
            if data.len() < DELTA_FLOOR {
                return Ok(Deltified::TooSmall);
            }
            if let Some(refused) = self.source_refusal(rid, source, budget, rewritten).await? {
                return Ok(refused);
            }
            let base = self.read_rid(source, budget).await?;
            if base.len() < DELTA_FLOOR {
                return Ok(Deltified::SmallSource);
            }
            let packed = delta_envelope(&base, &data, budget)?;
            drop(base);
            self.store_delta(rid, source, packed, budget, rewritten)
                .await
        }
        .await;
        self.record(result)
    }

    /// Make the checks of [`Self::deltify`] that follow the read of the target, with
    /// the sizes of a ready delta, and store that delta.
    /// # Arguments
    /// * `rid` - The target.
    /// * `source` - The source, which is not the target.
    /// * `sizes` - The sizes of the target and the source, which their names fix.
    /// * `budget` - The operation's content budget.
    /// * `rewritten` - The artifacts whose storage this commit changed.
    /// * `envelope` - Gives the envelope of the ready delta.
    /// # Returns
    /// What the call did.
    /// # Errors
    /// The errors of [`Self::deltify`], and those of `envelope`.
    async fn deltify_ready(
        &mut self,
        rid: i64,
        source: i64,
        sizes: (usize, usize),
        budget: &mut Budget,
        rewritten: &mut BTreeSet<i64>,
        envelope: impl FnOnce() -> Result<Option<Vec<u8>>, StorageError>,
    ) -> Result<Deltified, StorageError> {
        let (target_size, source_size) = sizes;
        if target_size < DELTA_FLOOR {
            return Ok(Deltified::TooSmall);
        }
        if let Some(refused) = self.source_refusal(rid, source, budget, rewritten).await? {
            return Ok(refused);
        }
        if source_size < DELTA_FLOOR {
            return Ok(Deltified::SmallSource);
        }
        // The delta was made before the transaction, so the call holds neither
        // artifact nor the tables of the encoder.
        self.store_delta(rid, source, envelope()?, budget, rewritten)
            .await
    }

    /// Make the checks of `content_deltify` between the size of the target and the read
    /// of the source: the same artifact, a private source of a public target, and a loop
    /// in the delta graph, which stores the source in full.
    /// # Arguments
    /// * `rid` - The target.
    /// * `source` - The source.
    /// * `budget` - The operation's content budget.
    /// * `rewritten` - The artifacts whose storage this commit changed.
    /// # Returns
    /// The outcome of a refusal, or `None` when the delta may be made.
    /// # Errors
    /// Refuses unreadable content, a loop of the walk, exhausted work and SQL failures.
    async fn source_refusal(
        &mut self,
        rid: i64,
        source: i64,
        budget: &mut Budget,
        rewritten: &mut BTreeSet<i64>,
    ) -> Result<Option<Deltified>, StorageError> {
        if source == rid {
            return Ok(Some(Deltified::SameArtifact));
        }
        if self.is_private(source).await? && !self.is_private(rid).await? {
            return Ok(Some(Deltified::PrivateSource));
        }
        let mut seen = BTreeSet::new();
        let mut ancestor = source;
        while let Some(next) = self.delta_source(ancestor).await? {
            super::visit_availability(&mut seen, next)?;
            if next == rid {
                self.undelta(source, budget, rewritten).await?;
                return Ok(Some(Deltified::Loop));
            }
            ancestor = next;
        }
        Ok(None)
    }

    /// Put smaller stored bytes in the row of one artifact, by a delete of the row and
    /// then an insert of it with the same RID, receive ID, size and name.
    ///
    /// An `UPDATE` that makes a row smaller leaves its page of the table as it is. So a
    /// page that held a full manifest stays mostly empty after the next commit makes
    /// that manifest a small delta, and the file grows by about one page for each
    /// commit. A `DELETE` lets SQLite merge a page that is less than a third full with
    /// the pages beside it, and the `INSERT` puts the row back at the same RID. The row
    /// holds the same values as after an `UPDATE`, so Fossil reads it the same way.
    /// # Arguments
    /// * `rid` - The artifact.
    /// * `packed` - Its new stored bytes.
    /// # Returns
    /// Success after the row holds the new bytes.
    /// # Errors
    /// Refuses a missing row and SQL failures.
    async fn shrink_content(&mut self, rid: i64, packed: Vec<u8>) -> Result<(), StorageError> {
        let rows = self
            .query_bound(
                "DELETE FROM blob WHERE rid=?1 RETURNING rcvid,size,uuid",
                vec![Value::Integer(rid)],
            )
            .await?;
        // One row of three values, or the transaction fails and rolls the delete back.
        (rows.len() == 1 && rows.iter().all(|row| row.len() == 3))
            .then_some(())
            .ok_or(StorageError::state("deltify target row unavailable"))?;
        let mut values = rows.into_iter().flatten();
        let mut next = || values.next().unwrap_or(Value::Null);
        let (rcvid, size, uuid) = (next(), next(), next());
        self.execute_bound(
            "INSERT INTO blob(rid,rcvid,size,uuid,content) VALUES(?1,?2,?3,?4,?5)",
            vec![Value::Integer(rid), rcvid, size, uuid, Value::Blob(packed)],
        )
        .await?;
        Ok(())
    }

    /// Store a target as a delta of its source, or leave it full when there is no
    /// envelope.
    /// # Arguments
    /// * `rid` - The target.
    /// * `source` - The source.
    /// * `packed` - The envelope of the delta, or `None` when it is not smaller.
    /// * `budget` - The operation's content budget.
    /// * `rewritten` - The artifacts whose storage this commit changed.
    /// # Returns
    /// [`Deltified::Made`], or [`Deltified::NotSmaller`] with no envelope.
    /// # Errors
    /// Refuses an envelope over the stored ceiling and SQL failures.
    async fn store_delta(
        &mut self,
        rid: i64,
        source: i64,
        packed: Option<Vec<u8>>,
        budget: &mut Budget,
        rewritten: &mut BTreeSet<i64>,
    ) -> Result<Deltified, StorageError> {
        let Some(packed) = packed else {
            return Ok(Deltified::NotSmaller);
        };
        budget.charge_stored(packed.len())?;
        self.shrink_content(rid, packed).await?;
        self.execute_bound(
            "REPLACE INTO delta(rid,srcid) VALUES(?1,?2)",
            vec![Value::Integer(rid), Value::Integer(source)],
        )
        .await?;
        rewritten.insert(rid);
        Ok(Deltified::Made)
    }

    /// Make one private artifact public, as `content_make_public` of Fossil does, put it
    /// in `unclustered`, as `fossil rebuild` does, and take it out of the private ledger.
    ///
    /// A public artifact must rebuild from public artifacts only. So when the artifact
    /// is a delta of a private source, it is stored in full first and read back. Fossil
    /// leaves that delta, which its own `test-integrity` then refuses.
    /// # Arguments
    /// * `rid` - A private artifact.
    /// * `budget` - The operation's content budget.
    /// # Returns
    /// Success after the artifact is public.
    /// # Errors
    /// Returns an earlier latched failure, and latches unreadable content, a full copy
    /// whose envelope is over the stored ceiling of one artifact, exhausted work and SQL
    /// failures.
    pub(in crate::storage) async fn make_public(
        &mut self,
        rid: i64,
        budget: &mut Budget,
    ) -> Result<(), StorageError> {
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        let result = async {
            // While the restore guard stands, no private artifact becomes public.
            self.refuse_restore_guard().await?;
            if let Some(source) = self.delta_source(rid).await?
                && self.is_private(source).await?
            {
                let mut rewritten = BTreeSet::new();
                self.undelta(rid, budget, &mut rewritten).await?;
                if rewritten.is_empty() {
                    return Err(StorageError::state(
                        "an artifact to publish does not fit in full in one stored artifact",
                    ));
                }
                self.prove_rewritten(&rewritten, budget).await?;
            }
            self.execute_bound(
                "DELETE FROM private WHERE rid=?1",
                vec![Value::Integer(rid)],
            )
            .await?;
            // Gossil made the artifact public, so the private ledger no longer lists it.
            self.execute_bound(
                "DELETE FROM g_private_ledger WHERE rid=?1",
                vec![Value::Integer(rid)],
            )
            .await?;
            self.execute_bound(
                "INSERT OR IGNORE INTO unclustered(rid) VALUES(?1)",
                vec![Value::Integer(rid)],
            )
            .await?;
            Ok(())
        }
        .await;
        self.record(result)
    }

    /// Read back each artifact whose storage the commit changed, as
    /// `verify_before_commit` of Fossil does before the transaction commits.
    ///
    /// The cache of the budget is emptied first, so each read applies the stored
    /// deltas and does not take a copy that a read made before the change. The chain
    /// reader checks the size and the full hash of every link, so each artifact must
    /// rebuild to its exact bytes. A delta also must not put a private source under a
    /// public artifact.
    /// # Arguments
    /// * `rewritten` - The artifacts whose storage the commit changed.
    /// * `budget` - The operation's content budget.
    /// # Returns
    /// Success when every artifact rebuilds to its bytes.
    /// # Errors
    /// Returns an earlier latched failure, and latches a corrupt or unavailable chain, a
    /// size or hash mismatch, a loop, a private source under a public artifact,
    /// exhausted work and SQL failures.
    pub(in crate::storage) async fn prove_rewritten(
        &mut self,
        rewritten: &BTreeSet<i64>,
        budget: &mut Budget,
    ) -> Result<(), StorageError> {
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        let result = async {
            budget.cache = Cache::default();
            for rid in rewritten {
                if let Some(source) = self.delta_source(*rid).await?
                    && self.is_private(source).await?
                    && !self.is_private(*rid).await?
                {
                    return Err(StorageError::state(
                        "public content has a private delta source",
                    ));
                }
                self.read_rid(*rid, budget).await?;
            }
            Ok(())
        }
        .await;
        self.record(result)
    }
}

#[cfg(test)]
#[path = "../../../tests/support/storage_content_deltify.rs"]
mod tests;
