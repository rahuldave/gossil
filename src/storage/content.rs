//! Bounded native envelopes, the one reader of delta chains and the proof of every chain.
//!
//! [`WriteTransaction::read_chain`] reads each stored artifact, full or a Fossil delta.
//! [`WriteTransaction::prove_content_storage`] rebuilds every artifact outward from the
//! full ones, as `rebuild_step` of Fossil does, for `gos v verify`. The submodule
//! `deltify` writes the deltas of a commit, as `content_deltify` of Fossil does.
//!
//! ## Recommendations
//! Supply finite ceilings for one artifact, and verify every reconstructed intermediate.
use super::{StorageError, WriteTransaction, metered_query::SqlWork, policy::Principal};
use crate::compression::{self, Unpacked};
use libsql::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub(super) mod deltify;

/// Turn a failure of the delta codec into the refusal of a content operation.
/// # Arguments
/// * `error` - The failure of [`crate::delta::apply`] or [`crate::delta::create`].
/// # Returns
/// The refusal, which keeps the failure as its cause.
fn delta_failure(error: crate::delta::DeltaError) -> StorageError {
    StorageError::caused(format!("native content delta: {error}"), error)
}

/// Turn a failure of the compressor into the refusal of a content operation.
/// # Arguments
/// * `error` - The failure of [`compression::pack_bounded`].
/// # Returns
/// The refusal, which keeps the failure as its cause.
fn compression_failure(error: compression::BlobError) -> StorageError {
    StorageError::caused(format!("native content compression: {error}"), error)
}

/// Finite caller-selected limits; no implicit unbounded fallback exists.
///
/// No limit bounds the length of a delta chain, as in Fossil. A chain ends at a full
/// artifact, and a chain that comes back to one of its own artifacts is refused, so a
/// read takes at most one step for each `blob` row.
#[derive(Clone, Copy)]
pub struct Limits {
    /// Largest compressed envelope accepted for one RID, before reading its payload.
    pub max_stored_bytes: u64,
    /// Largest decoded envelope or reconstructed blob; at most i32::MAX.
    pub max_output_bytes: u32,
    /// Total compressed envelope bytes consumed by the operation; positive.
    pub max_total_stored_bytes: u64,
    /// Total decoded content and reconstructed intermediates; positive.
    /// Catalog 15 operations also charge metadata, parser, capture and retained SQL work.
    pub max_total_decoded_bytes: u64,
}
impl Limits {
    /// Validate before loading or allocating repository bytes.
    /// # Returns
    /// Validated finite operation limits.
    /// # Errors
    /// Rejects zero stored or aggregate ceilings, or an output ceiling above `i32::MAX`.
    fn validate(self) -> Result<Self, StorageError> {
        if self.max_stored_bytes == 0
            || self.max_output_bytes > i32::MAX as u32
            || self.max_total_stored_bytes == 0
            || self.max_total_decoded_bytes == 0
        {
            return Err(StorageError::state("invalid finite content limits"));
        }
        Ok(self)
    }
}

/// The content cache keeps at most this many entries, as `content_cache_insert` of Fossil does.
const CACHE_ENTRIES: usize = 2000;
/// The content cache keeps at most this many bytes, as `content_cache_insert` of Fossil does.
///
/// The cache keeps no artifact over an eighth of this, 32,000,000 bytes. Fossil keeps
/// only intermediates of a chain. This cache also keeps the artifact that a read
/// returns, so it holds a second copy of it, and the read of one large file must not
/// hold two copies of it.
const CACHE_BYTES: usize = 256_000_000;
/// A reconstruction keeps every eighth intermediate, as `content_get` of Fossil does.
const CACHE_STEP: usize = 8;
/// The proof of every artifact keeps at most this many bytes of the sources whose
/// deltas wait, besides the source of the next delta.
///
/// A source over the ceiling is read again when its next delta comes. Fossil keeps the
/// bytes of each level of the tree in the recursion of `rebuild_step`, with no ceiling.
#[cfg(not(test))]
const PROOF_HELD_BYTES: usize = CACHE_BYTES / 4;
/// The unit tests keep two small sources at most, so that each tree of deltas in
/// them drops and reads sources again.
#[cfg(test)]
const PROOF_HELD_BYTES: usize = 16_384;

/// One proven source on the stack of the proof, with the deltas against it that wait.
struct WaitingSource {
    /// The RID of the source.
    rid: i64,
    /// The lowest RID of the deltas read so far, which the next page reads below, or
    /// `None` before the first page.
    before: Option<i64>,
    /// The RIDs of the current page that wait, the next one last.
    children: Vec<i64>,
    /// The verified bytes of the source, or `None` after the proof dropped them.
    bytes: Option<Vec<u8>>,
}

/// A `Cached` entry holds one reconstructed artifact that the cache keeps.
struct Cached {
    /// Full native name of the bytes, which a hit must match.
    hash: String,
    /// The verified bytes.
    bytes: Vec<u8>,
    /// The age of the last use. The oldest entry leaves first.
    age: u64,
}

/// A `Cache` holds the verified artifacts that one operation reconstructed, by RID.
///
/// A read of an old version stops at the first artifact of its chain that the cache
/// holds. So a walk from the newest check-in to the oldest applies one delta for each
/// manifest, and not one for each later check-in. A hit must match the name and size of
/// the row that the read found, and each kept artifact had its size and name verified.
struct Cache {
    /// The most entries, [`CACHE_ENTRIES`] outside the unit controls.
    max_entries: usize,
    /// The most bytes, [`CACHE_BYTES`] outside the unit controls. An artifact over an
    /// eighth of it is not kept.
    max_bytes: usize,
    /// The kept artifacts.
    entries: HashMap<i64, Cached>,
    /// The sum of the bytes of the kept artifacts.
    bytes: usize,
    /// The next age to give.
    age: u64,
}
impl Default for Cache {
    /// An empty cache with the ceilings of Fossil.
    fn default() -> Self {
        Self::with_ceilings(CACHE_ENTRIES, CACHE_BYTES)
    }
}
impl Cache {
    /// Make an empty cache with explicit ceilings.
    /// # Arguments
    /// * `max_entries` - The most entries.
    /// * `max_bytes` - The most bytes.
    /// # Returns
    /// The empty cache.
    fn with_ceilings(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            max_entries,
            max_bytes,
            entries: HashMap::new(),
            bytes: 0,
            age: 0,
        }
    }
    /// Find a kept artifact that matches one stored row.
    /// # Arguments
    /// * `rid` - The RID of the row.
    /// * `hash` - The native name of the row.
    /// * `size` - The size of the row.
    /// # Returns
    /// The kept bytes, when the name and size match.
    fn get(&mut self, rid: i64, hash: &str, size: i64) -> Option<&[u8]> {
        let age = self.age;
        let entry = self
            .entries
            .get_mut(&rid)
            .filter(|entry| entry.hash == hash && entry.bytes.len() as u64 == size as u64)?;
        entry.age = age;
        self.age += 1;
        Some(&entry.bytes)
    }
    /// Keep a copy of verified bytes, and drop the oldest entries over the ceilings.
    /// # Arguments
    /// * `rid` - The RID of the artifact.
    /// * `hash` - Its verified native name.
    /// * `bytes` - Its verified bytes.
    fn insert(&mut self, rid: i64, hash: &str, bytes: &[u8]) {
        if bytes.len() > self.max_bytes / 8 {
            return;
        }
        if let Some(old) = self.entries.remove(&rid) {
            self.bytes -= old.bytes.len();
        }
        loop {
            let full =
                self.entries.len() >= self.max_entries || self.bytes + bytes.len() > self.max_bytes;
            let oldest = self
                .entries
                .iter()
                .filter(|_| full)
                .min_by_key(|(_, entry)| entry.age)
                .map(|(rid, _)| *rid);
            let Some(old) = oldest.and_then(|rid| self.entries.remove(&rid)) else {
                break;
            };
            self.bytes -= old.bytes.len();
        }
        self.bytes += bytes.len();
        self.entries.insert(
            rid,
            Cached {
                hash: hash.to_owned(),
                bytes: bytes.to_vec(),
                age: self.age,
            },
        );
        self.age += 1;
    }
}

/// One complete operation's work accounting, including every traversed RID.
pub(super) struct Budget {
    /// Validated caller ceilings for this operation.
    limits: Limits,
    /// Aggregate compressed bytes charged so far.
    stored: u64,
    /// Aggregate decoded and reconstructed bytes charged so far.
    decoded: u64,
    /// Native row identifiers already visited in this reconstruction.
    visited: BTreeSet<i64>,
    /// The largest reservation charged for each whole shared surface since the current admission began.
    reserved: BTreeMap<&'static str, u64>,
    /// The table comparisons with replay that passed on this ledger.
    compared: usize,
    /// The artifacts that this operation reconstructed, which later reads reuse.
    cache: Cache,
}
impl Budget {
    /// Bound a new compression result by both remaining work ledgers.
    /// # Returns
    /// Largest packed output that fits the envelope, stored and ownership ceilings.
    /// The caller must still debit actual stored bytes and owned bind bytes afterward.
    pub(super) fn packed_output_ceiling(&self) -> usize {
        usize::try_from(
            self.limits
                .max_stored_bytes
                .min(
                    self.limits
                        .max_total_stored_bytes
                        .saturating_sub(self.stored),
                )
                .min(
                    self.limits
                        .max_total_decoded_bytes
                        .saturating_sub(self.decoded),
                ),
        )
        .unwrap_or(usize::MAX)
    }

    /// Charge a newly compressed output without entering a reconstruction chain.
    /// # Arguments
    /// * `length` - Complete compressed envelope length.
    /// # Returns
    /// Success when individual and cumulative stored ceilings admit the output.
    /// # Errors
    /// Refuses an oversized envelope, arithmetic overflow or exhausted stored work.
    pub(super) fn charge_stored(&mut self, length: usize) -> Result<(), StorageError> {
        let length = u64::try_from(length)
            .map_err(|_| StorageError::state("stored content size overflow"))?;
        if length > self.limits.max_stored_bytes {
            return Err(StorageError::state("stored content limit"));
        }
        self.stored = self
            .stored
            .checked_add(length)
            .filter(|total| *total <= self.limits.max_total_stored_bytes)
            .ok_or_else(|| StorageError::state("total stored content limit"))?;
        Ok(())
    }
    /// Start empty accounting after validating every finite ceiling.
    /// # Arguments
    /// * `limits` - Explicit finite bounds for this operation.
    /// # Returns
    /// Empty accounting with validated finite limits.
    /// # Errors
    /// Rejects invalid finite limits.
    pub(super) fn new(limits: Limits) -> Result<Self, StorageError> {
        Ok(Self {
            limits: limits.validate()?,
            stored: 0,
            decoded: 0,
            visited: BTreeSet::new(),
            reserved: BTreeMap::new(),
            compared: 0,
            cache: Cache::default(),
        })
    }
    /// Charge before consuming an envelope; a repeated RID always fails.
    ///
    /// The visited RIDs of one read are distinct rows of `blob`, so a read enters at
    /// most one RID for each row, and a loop fails at its first repeated RID.
    /// # Arguments
    /// * `rid` - Native artifact row identifier.
    /// * `length` - Byte length to charge to this budget.
    /// # Returns
    /// Success after charging one previously unseen native row.
    /// # Errors
    /// Rejects invalid or repeated RIDs, stored envelope size or aggregate stored work.
    fn enter(&mut self, rid: i64, length: u64) -> Result<(), StorageError> {
        if rid <= 0 || self.visited.contains(&rid) {
            return Err(StorageError::state("content delta cycle or invalid RID"));
        }
        if length > self.limits.max_stored_bytes {
            return Err(StorageError::state("stored content limit"));
        }
        self.stored = self
            .stored
            .checked_add(length)
            .filter(|n| *n <= self.limits.max_total_stored_bytes)
            .ok_or_else(|| StorageError::state("total stored content limit"))?;
        self.visited.insert(rid);
        Ok(())
    }
    /// Charge decompressed instructions and all reconstructed intermediate bytes.
    /// # Arguments
    /// * `length` - Byte length to charge to this budget.
    /// # Returns
    /// Success after charging decoded work within the total ceiling.
    /// # Errors
    /// Rejects aggregate decoded work overflow or a total above the caller ceiling.
    pub(super) fn charge_decoded(&mut self, length: usize) -> Result<(), StorageError> {
        self.decoded = self
            .decoded
            .checked_add(length as u64)
            .filter(|n| *n <= self.limits.max_total_decoded_bytes)
            .ok_or_else(|| StorageError::state("total decoded content limit"))?;
        Ok(())
    }
    /// Copy a kept artifact that matches one stored row, and charge the copy.
    /// # Arguments
    /// * `link` - The stored row.
    /// # Returns
    /// The verified bytes of the row, or `None` when the cache does not hold them.
    /// # Errors
    /// Refuses exhausted decoded work.
    fn recall(&mut self, link: &ChainLink) -> Result<Option<Vec<u8>>, StorageError> {
        let Some(bytes) = self
            .cache
            .get(link.rid, &link.hash, link.size)
            .map(<[u8]>::to_vec)
        else {
            return Ok(None);
        };
        self.charge_decoded(bytes.len())?;
        Ok(Some(bytes))
    }
    /// Keep a copy of a verified artifact in the cache.
    ///
    /// The fixed ceilings of the cache bound its memory, so the copy is not charged to
    /// the decoded work. A later read that uses the copy charges it.
    /// # Arguments
    /// * `link` - The stored row of the artifact.
    /// * `bytes` - Its verified bytes.
    fn remember(&mut self, link: &ChainLink, bytes: &[u8]) {
        self.cache.insert(link.rid, &link.hash, bytes);
    }
    /// Return the decoded work charged so far, for the unit controls of admission cost.
    /// # Returns
    /// The aggregate decoded bytes charged to this ledger.
    #[cfg(test)]
    pub(super) fn decoded(&self) -> u64 {
        self.decoded
    }
    /// Count one table comparison with replay that passed.
    pub(super) fn count_comparison(&mut self) {
        self.compared = self.compared.saturating_add(1);
    }
    /// Return the table comparisons with replay that passed on this ledger.
    /// # Returns
    /// The count, which `gos v verify` prints.
    pub(super) fn compared(&self) -> usize {
        self.compared
    }
    /// Start a new admission, so that each shared surface is reserved again, once.
    /// # Returns
    /// Nothing. The work already charged stays charged.
    pub(super) fn begin_admission(&mut self) {
        self.reserved.clear();
    }
    /// Charge a reservation for one whole shared surface once per admission.
    ///
    /// A query that reads a whole surface, such as the repository text or the schema,
    /// holds its rows only until the next query. The first reservation of a surface
    /// after [`Self::begin_admission`] charges all of it. A later one charges only its
    /// growth over the largest reservation of that surface so far.
    /// # Arguments
    /// * `surface` - The fixed name of the surface.
    /// * `reservation` - Bytes that one read of the whole surface could hold now.
    /// # Returns
    /// Success after charging the growth.
    /// # Errors
    /// Refuses exhausted decoded work, and then charges and records nothing.
    pub(super) fn charge_reserved(
        &mut self,
        surface: &'static str,
        reservation: usize,
    ) -> Result<(), StorageError> {
        let reservation = reservation as u64;
        let held = self.reserved.get(surface).copied().unwrap_or(0);
        self.decoded = self
            .decoded
            .checked_add(reservation.saturating_sub(held))
            .filter(|n| *n <= self.limits.max_total_decoded_bytes)
            .ok_or_else(|| StorageError::state("total decoded content limit"))?;
        self.reserved.insert(surface, held.max(reservation));
        Ok(())
    }
    /// Bound the output of one delta application by both decoded ceilings.
    /// # Returns
    /// The smaller of the per-object output ceiling and the remaining decoded work.
    fn delta_output_ceiling(&self) -> u32 {
        let remaining = self
            .limits
            .max_total_decoded_bytes
            .saturating_sub(self.decoded);
        // The minimum is at most `max_output_bytes`, so it fits `u32`.
        u32::try_from(u64::from(self.limits.max_output_bytes).min(remaining)).unwrap_or(u32::MAX)
    }
    /// Preserve native capacity/trailing semantics while rejecting the short no-op.
    /// # Arguments
    /// * `bytes` - Input bytes for this operation.
    /// # Returns
    /// Owned unpacked bytes charged to this operation.
    /// # Errors
    /// Rejects malformed or short envelopes, decode limits and exhausted decoded work.
    fn unpack(&mut self, bytes: &[u8]) -> Result<Vec<u8>, StorageError> {
        let remaining = self
            .limits
            .max_total_decoded_bytes
            .checked_sub(self.decoded)
            .ok_or_else(|| StorageError::state("total decoded content limit"))?;
        let ceiling = u64::from(self.limits.max_output_bytes).min(remaining) as usize;
        let output = compression::unpack(bytes, ceiling).map_err(|error| {
            StorageError::caused(format!("native content envelope: {error}"), error)
        })?;
        match output {
            Unpacked::NoPayload => Err(StorageError::state(
                "native content envelope has no payload",
            )),
            Unpacked::Bytes(output) => {
                self.charge_decoded(output.len())?;
                Ok(output)
            }
        }
    }
}
/// Decode the fixed identity query into owned integers; reject duplicate or malformed engine rows.
/// # Arguments
/// * `rows` - Materialized native identity query rows.
/// # Returns
/// The native row identifier and exact size, if the name exists.
/// # Errors
/// Rejects duplicate identity rows or fields with unexpected native storage types.
fn content_identity(rows: &[Vec<Value>]) -> Result<Option<(i64, i64)>, StorageError> {
    match rows {
        [] => Ok(None),
        [row] => match row.as_slice() {
            [Value::Integer(rid), Value::Integer(size)] => Ok(Some((*rid, *size))),
            _ => Err(StorageError::state("corrupt native content identity")),
        },
        _ => Err(StorageError::state("duplicate native content identity")),
    }
}

/// Availability, shun state and delta baseline of one RID.
const AVAILABILITY_ROW: &str = "SELECT b.size,d.srcid,EXISTS(SELECT 1 FROM shun s WHERE s.uuid=b.uuid) FROM blob b LEFT JOIN delta d ON d.rid=b.rid WHERE b.rid=?1";
/// Identity, size, stored length and delta baseline of one unshunned name.
const CHAIN_ROW: &str = "SELECT b.rid,b.size,b.uuid,length(b.content),d.srcid FROM blob b LEFT JOIN delta d ON d.rid=b.rid WHERE b.uuid=?1 AND NOT EXISTS(SELECT 1 FROM shun WHERE uuid=b.uuid)";
/// The stored envelope of one RID.
const PAYLOAD_ROW: &str = "SELECT content FROM blob WHERE rid=?1";
/// The native name of one RID.
const NAME_ROW: &str = "SELECT uuid FROM blob WHERE rid=?1";
/// A shun row for one name.
const SHUN_ROW: &str = "SELECT 1 FROM shun WHERE uuid=?1";
/// The paths and the time of the purge of a hash that has no row in `blob`. The query
/// gives no row when no purge names such a hash.
const PURGED_ROW: &str = "SELECT group_concat(path,', '),max(purged_at) FROM (SELECT path,purged_at FROM g_purged WHERE artifact_hash=?1 AND NOT EXISTS(SELECT 1 FROM blob WHERE uuid=?1) ORDER BY path) HAVING count(*)>0";
/// The RID and size of one name.
const IDENTITY_ROW: &str = "SELECT rid,size FROM blob WHERE uuid=?1";
/// The RID of one name.
const RID_ROW: &str = "SELECT rid FROM blob WHERE uuid=?1";
/// Private membership for one RID of catalog 1, unless a public receipt names its content.
const PRIVATE_INSERT: &str = "INSERT OR IGNORE INTO private(rid) SELECT ?1 WHERE NOT EXISTS(SELECT 1 FROM g_public_receipt WHERE native_hash=?2)";
/// Private membership for one RID of the newest catalog, when the put wrote its row.
/// `?2` is 1 for a new row. A row that held a phantom or an unavailable delta keeps its scope.
const LEDGER_PRIVATE_INSERT: &str = "INSERT OR IGNORE INTO private(rid) SELECT ?1 WHERE ?2";
/// The row of the private ledger for one private RID that the put wrote, so that the
/// proof refuses it when stock Fossil makes it public.
const LEDGER_INSERT: &str = "INSERT OR IGNORE INTO g_private_ledger(rid) SELECT ?1 WHERE EXISTS(SELECT 1 FROM private WHERE rid=?1)";
/// Every orphan, delta or required typed dependent of one RID and name.
const DEPENDENT_ROWS: &str = "SELECT 1 FROM orphan WHERE baseline=?1 UNION ALL SELECT 1 FROM delta WHERE srcid=?1 UNION ALL SELECT 1 FROM g_dependency WHERE target_hash=?2 AND required=1";

/// The checks of the `delta` table that the proof makes first, each with its refusal.
///
/// Each query answers 0 when its check passes.
const DELTA_CHECKS: [(&str, &str); 4] = [
    (
        "SELECT EXISTS(SELECT 1 FROM delta WHERE typeof(srcid)<>'integer')",
        "corrupt delta baseline RID",
    ),
    (
        "SELECT EXISTS(SELECT 1 FROM delta d WHERE NOT EXISTS(SELECT 1 FROM blob b WHERE b.rid=d.rid AND b.size>=0))",
        "content delta target unavailable",
    ),
    (
        "SELECT EXISTS(SELECT 1 FROM delta d WHERE NOT EXISTS(SELECT 1 FROM blob b WHERE b.rid=d.srcid AND b.size>=0))",
        "content delta source unavailable",
    ),
    (
        "SELECT EXISTS(SELECT 1 FROM delta d WHERE EXISTS(SELECT 1 FROM private p WHERE p.rid=d.srcid) AND NOT EXISTS(SELECT 1 FROM private p WHERE p.rid=d.rid))",
        "public content has a private delta source",
    ),
];
/// The query reads one page of the full artifacts after a RID, in RID order.
const FULL_ROOTS: &str = "SELECT rid FROM blob WHERE rid>?1 AND size>=0 AND NOT EXISTS(SELECT 1 FROM delta d WHERE d.rid=blob.rid) ORDER BY rid LIMIT 256";
/// The query reads the first page of the artifacts stored as a delta against one RID,
/// from the highest RID down.
const DELTA_CHILDREN_FIRST: &str =
    "SELECT rid FROM delta WHERE srcid=?1 ORDER BY rid DESC LIMIT 256";
/// The query reads the next page of the artifacts stored as a delta against one RID,
/// below a RID, from the highest RID down.
const DELTA_CHILDREN: &str =
    "SELECT rid FROM delta WHERE srcid=?1 AND rid<?2 ORDER BY rid DESC LIMIT 256";
/// The query says whether any artifact is stored as a delta against one RID.
const DELTA_ANY: &str = "SELECT EXISTS(SELECT 1 FROM delta WHERE srcid=?1)";
/// The query reads the size, name, envelope length and envelope type of one RID, for
/// the proof, without the envelope.
const PROOF_ROW: &str = "SELECT size,uuid,length(content),typeof(content) FROM blob WHERE rid=?1";
/// The query counts the delta rows.
const DELTA_COUNT: &str = "SELECT count(*) FROM delta";

/// Decode the one RID of a proof row.
/// # Arguments
/// * `row` - One row of [`FULL_ROOTS`] or [`DELTA_CHILDREN`].
/// # Returns
/// The RID.
/// # Errors
/// Refuses a row that is not one integer.
fn proof_rid(row: &[Value]) -> Result<i64, StorageError> {
    match row {
        [Value::Integer(rid)] => Ok(*rid),
        _ => Err(StorageError::state("corrupt native content row")),
    }
}

/// One step of an availability walk along an old delta chain.
#[derive(Debug, PartialEq, Eq)]
enum Availability {
    /// A missing row or a phantom stops reconstruction.
    Unavailable,
    /// A full envelope ends the chain.
    Full,
    /// A delta continues at this baseline RID.
    Delta(i64),
}

/// Decode one row of [`AVAILABILITY_ROW`].
/// # Arguments
/// * `rows` - Materialized availability rows of one RID.
/// # Returns
/// Whether the RID is unavailable, full or a delta, and its baseline.
/// # Errors
/// Rejects a shunned RID, a malformed row and a baseline that is not an integer.
fn availability(rows: &[Vec<Value>]) -> Result<Availability, StorageError> {
    let [row] = rows else {
        return Ok(Availability::Unavailable);
    };
    let [Value::Integer(size), source, Value::Integer(shunned)] = row.as_slice() else {
        return Err(StorageError::state("corrupt native availability row"));
    };
    if *shunned != 0 {
        return Err(StorageError::state("content unavailable"));
    }
    if *size < 0 {
        return Ok(Availability::Unavailable);
    }
    match source {
        Value::Null => Ok(Availability::Full),
        Value::Integer(source) => Ok(Availability::Delta(*source)),
        _ => Err(StorageError::state("corrupt delta baseline RID")),
    }
}

/// One stored link of a content chain, before reconstruction.
struct ChainLink {
    /// Native RID of the link.
    rid: i64,
    /// Exact size of the reconstructed bytes of the link.
    size: i64,
    /// Full native name of the reconstructed bytes.
    hash: String,
    /// Length of the stored envelope.
    length: u64,
    /// Delta baseline RID, or `None` for a full envelope.
    source: Option<i64>,
}

/// Decode one row of [`CHAIN_ROW`].
/// # Arguments
/// * `rows` - Materialized chain rows of one name.
/// # Returns
/// The stored link of that name.
/// # Errors
/// Rejects an absent name or phantom as unavailable, and a malformed row as corrupt.
fn chain_link(rows: &[Vec<Value>]) -> Result<ChainLink, StorageError> {
    let [row] = rows else {
        return Err(StorageError::state("content unavailable"));
    };
    let [
        Value::Integer(rid),
        Value::Integer(size),
        Value::Text(hash),
        length,
        source,
    ] = row.as_slice()
    else {
        return Err(StorageError::state("corrupt native content row"));
    };
    if *size < 0 {
        return Err(StorageError::state("content unavailable"));
    }
    let Value::Integer(length) = length else {
        return Err(StorageError::state("corrupt native content row"));
    };
    let length = u64::try_from(*length).map_err(|_| StorageError::state("content unavailable"))?;
    let source = match source {
        Value::Null => None,
        Value::Integer(source) => Some(*source),
        _ => return Err(StorageError::state("corrupt delta baseline RID")),
    };
    Ok(ChainLink {
        rid: *rid,
        size: *size,
        hash: hash.clone(),
        length,
        source,
    })
}

/// Decode one row of [`PAYLOAD_ROW`].
/// # Arguments
/// * `rows` - Materialized payload rows of one RID.
/// # Returns
/// The stored envelope bytes.
/// # Errors
/// Rejects an absent row and a payload that is not a blob.
fn payload(rows: &[Vec<Value>]) -> Result<&[u8], StorageError> {
    let [row] = rows else {
        return Err(StorageError::state("content unavailable"));
    };
    let [Value::Blob(packed)] = row.as_slice() else {
        return Err(StorageError::state("corrupt native content payload"));
    };
    Ok(packed)
}

/// Check that a payload has the length that the row of the proof gave.
/// # Arguments
/// * `packed` - The payload.
/// * `length` - The length of the content in the row of the proof.
/// # Returns
/// Success when both lengths agree.
/// # Errors
/// Refuses another length.
fn same_length(packed: &[u8], length: i64) -> Result<(), StorageError> {
    if packed.len() as u64 != length as u64 {
        return Err(StorageError::state("corrupt native content row"));
    }
    Ok(())
}

/// Decode one row of [`NAME_ROW`] for a delta baseline.
/// # Arguments
/// * `rows` - Materialized name rows of one RID.
/// # Returns
/// The native name of the baseline.
/// # Errors
/// Rejects an absent baseline and a name that is not text.
fn baseline_name(rows: &[Vec<Value>]) -> Result<String, StorageError> {
    let [row] = rows else {
        return Err(StorageError::state("content unavailable"));
    };
    let [Value::Text(hash)] = row.as_slice() else {
        return Err(StorageError::state("corrupt native baseline"));
    };
    Ok(hash.clone())
}

/// Decode one row of [`RID_ROW`] after a write.
/// # Arguments
/// * `rows` - Materialized RID rows of one name.
/// # Returns
/// The RID of the stored name.
/// # Errors
/// Rejects an absent row and a RID that is not an integer.
fn stored_rid(rows: &[Vec<Value>]) -> Result<i64, StorageError> {
    let [row] = rows else {
        return Err(StorageError::state("missing stored content identity"));
    };
    let [Value::Integer(rid)] = row.as_slice() else {
        return Err(StorageError::state("corrupt stored content identity"));
    };
    Ok(*rid)
}
/// Record one RID of an availability walk, before its row is read.
///
/// Each RID of the walk is a distinct row of `blob`, so the walk ends after at most
/// one step for each row, as the loop check of `content_get` in Fossil does.
/// # Arguments
/// * `seen` - RIDs that the walk has visited.
/// * `rid` - Next RID of the walk.
/// # Returns
/// Unit when the RID is new.
/// # Errors
/// Rejects a repeated RID as a cycle.
fn visit_availability(seen: &mut BTreeSet<i64>, rid: i64) -> Result<(), StorageError> {
    if !seen.insert(rid) {
        return Err(StorageError::state("content delta cycle"));
    }
    Ok(())
}

/// A `SqlMeter` says how a chain read meters its SQL.
pub(super) enum SqlMeter<'a> {
    /// Each query runs with no SQL ledger.
    Unmetered,
    /// Each query charges the operation's SQL rows and payload bytes first.
    Metered(&'a mut SqlWork),
}

impl WriteTransaction<'_> {
    /// Identify missing/phantom old delta dependencies without treating corruption as recoverable.
    /// # Arguments
    /// * `start` - First native row identifier in the old delta chain.
    /// # Returns
    /// Whether a missing or phantom baseline prevents reconstruction.
    /// # Errors
    /// Rejects cycles, shunned content, corrupt rows and SQL failures.
    async fn old_delta_is_unavailable(&mut self, start: i64) -> Result<bool, StorageError> {
        let mut rid = start;
        let mut seen = BTreeSet::new();
        loop {
            visit_availability(&mut seen, rid)?;
            let rows = self
                .query_bound(AVAILABILITY_ROW, vec![Value::Integer(rid)])
                .await?;
            match availability(&rows)? {
                Availability::Unavailable => return Ok(true),
                Availability::Full => return Ok(false),
                Availability::Delta(source) => rid = source,
            }
        }
    }
    /// Identify missing or phantom old delta dependencies, and charge every result to the
    /// operation's allowances.
    /// # Arguments
    /// * `start` - First native row identifier in the old delta chain.
    /// * `sql` - The operation's remaining SQL rows and payload bytes.
    /// * `budget` - The operation's content budget, with no reset.
    /// # Returns
    /// Whether a missing or phantom baseline prevents reconstruction.
    /// # Errors
    /// Rejects cycles, shunned content, corrupt rows, exhausted work and SQL failures.
    async fn old_delta_is_unavailable_with_sql(
        &mut self,
        start: i64,
        sql: &mut SqlWork,
        budget: &mut Budget,
    ) -> Result<bool, StorageError> {
        let mut rid = start;
        let mut seen = BTreeSet::new();
        loop {
            visit_availability(&mut seen, rid)?;
            let rows = self
                .query_bound_work(AVAILABILITY_ROW, vec![Value::Integer(rid)], 3, sql, budget)
                .await?;
            match availability(&rows)? {
                Availability::Unavailable => return Ok(true),
                Availability::Full => return Ok(false),
                Availability::Delta(source) => rid = source,
            }
        }
    }
    /// Store private file bytes, keeping public identities public and refusing unresolved dependents.
    /// # Arguments
    /// * `principal` - Sealed local repository and owner binding.
    /// * `name` - Full native content hash to verify.
    /// * `bytes` - Input bytes for this operation.
    /// * `limits` - Explicit finite bounds for this operation.
    /// # Returns
    /// Success after verified private storage or supported deduplication.
    /// # Errors
    /// Rejects invalid policy, hash mismatch, limits, corrupt content, required dependents and SQL failures.
    pub(super) async fn put_private_file_content(
        &mut self,
        principal: &super::policy::Principal,
        name: &str,
        bytes: &[u8],
        limits: Limits,
    ) -> Result<i64, StorageError> {
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        let result = async {
            let limits = limits.validate()?;
            if bytes.len() as u64 > u64::from(limits.max_output_bytes) {
                return Err(StorageError::state("content output limit"));
            }
            let remaining_decoded = limits
                .max_total_decoded_bytes
                .checked_sub(bytes.len() as u64)
                .ok_or_else(|| StorageError::state("total decoded content limit"))?;
            self.verify_content_name(name, bytes)?;
            self.validate_principal(principal).await?;
            let named = || vec![Value::Text(name.into())];
            if !self.query_bound(SHUN_ROW, named()).await?.is_empty() {
                return Err(StorageError::state("content unavailable"));
            }
            let existing = self.query_bound(IDENTITY_ROW, named()).await?;
            let rid = match content_identity(&existing)? {
                Some((rid, size)) => {
                    if size >= 0 && !self.old_delta_is_unavailable(rid).await? {
                        let read = Limits {
                            max_total_decoded_bytes: remaining_decoded,
                            ..limits
                        };
                        // The read verifies the stored bytes against `name`, which `bytes`
                        // already matches, so a readable copy equals `bytes`.
                        self.read_owner_content(principal, name, read).await?;
                        return Ok(rid);
                    }
                    Some(rid)
                }
                None => None,
            };
            let stored_ceiling =
                usize::try_from(limits.max_stored_bytes.min(limits.max_total_stored_bytes))
                    .unwrap_or(usize::MAX);
            let packed = compression::pack_bounded(bytes, -1, stored_ceiling)
                .map_err(compression_failure)?;
            let mut budget = Budget::new(limits)?;
            budget.enter(rid.unwrap_or(1), packed.len() as u64)?;
            budget.charge_decoded(bytes.len())?;
            let size = Value::Integer(bytes.len() as i64);
            if let Some(rid) = rid {
                // An orphan, a delta or a required typed record that waits on this RID needs
                // a crosslink that this build lacks, so the put refuses to fulfill it.
                let dependents = self
                    .query_bound(
                        DEPENDENT_ROWS,
                        vec![Value::Integer(rid), Value::Text(name.into())],
                    )
                    .await?;
                if !dependents.is_empty() {
                    return Err(StorageError::state(
                        "required dependent crosslink unavailable",
                    ));
                }
                let rid = Value::Integer(rid);
                self.execute_bound("DELETE FROM delta WHERE rid=?1", vec![rid.clone()])
                    .await?;
                self.execute_bound(
                    "UPDATE blob SET size=?1,content=?2 WHERE rid=?3",
                    vec![size, Value::Blob(packed), rid.clone()],
                )
                .await?;
                self.execute_bound("DELETE FROM phantom WHERE rid=?1", vec![rid])
                    .await?;
            } else {
                self.execute_bound(
                    "INSERT INTO blob(size,uuid,content) VALUES(?1,?2,?3)",
                    vec![size, Value::Text(name.into()), Value::Blob(packed)],
                )
                .await?;
            }
            let rows = self.query_bound(RID_ROW, named()).await?;
            let rid = stored_rid(&rows)?;
            self.execute_bound(
                PRIVATE_INSERT,
                vec![Value::Integer(rid), Value::Text(name.into())],
            )
            .await?;
            Ok(rid)
        }
        .await;
        self.record(result)
    }
    /// Store private file bytes with one caller-owned budget, and charge every result to the
    /// operation's SQL allowance.
    ///
    /// The method follows the rules of [`Self::put_private_file_content`]. Public identities
    /// stay public, identical bytes deduplicate, and full bytes replace a phantom or an
    /// unavailable delta target unless a required dependent waits on it. The route admits
    /// only the newest catalog, through [`Self::validate_principal_with_sql`]. A new row
    /// enters `private`, and each private row that the put writes gets a row of the
    /// private ledger. A row that held a phantom or an unavailable delta keeps its scope.
    /// # Arguments
    /// * `principal` - Sealed local repository and owner binding.
    /// * `name` - Full native content hash to verify.
    /// * `bytes` - Complete uncompressed content.
    /// * `budget` - The operation's content budget, charged for the input, every result
    ///   and the new envelope, with no reset.
    /// * `sql` - The operation's remaining SQL rows and payload bytes.
    /// # Returns
    /// The RID of the stored or deduplicated content.
    /// # Errors
    /// Returns an earlier latched failure, and latches invalid policy, a hash mismatch,
    /// shunned or corrupt content, required dependents, exhausted allowances, and
    /// compression and SQL failures.
    pub(super) async fn put_private_file_content_budget_with_sql(
        &mut self,
        principal: &Principal,
        name: &str,
        bytes: &[u8],
        budget: &mut Budget,
        sql: &mut SqlWork,
    ) -> Result<i64, StorageError> {
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        let result = async {
            let limits = budget.limits;
            if bytes.len() as u64 > u64::from(limits.max_output_bytes) {
                return Err(StorageError::state("content output limit"));
            }
            budget.charge_decoded(bytes.len())?;
            self.verify_content_name(name, bytes)?;
            self.validate_principal_with_sql(principal, sql, budget)
                .await?;
            let named = || vec![Value::Text(name.into())];
            let shunned = self
                .query_bound_work(SHUN_ROW, named(), 1, sql, budget)
                .await?;
            if !shunned.is_empty() {
                return Err(StorageError::state("content unavailable"));
            }
            let existing = self
                .query_bound_work(IDENTITY_ROW, named(), 2, sql, budget)
                .await?;
            let rid = match content_identity(&existing)? {
                Some((rid, size)) => {
                    let unavailable = size < 0
                        || self
                            .old_delta_is_unavailable_with_sql(rid, sql, budget)
                            .await?;
                    if !unavailable {
                        // The read verifies the stored bytes against `name`, which `bytes`
                        // already matches, so a readable copy equals `bytes`.
                        self.read_owner_content_budget_with_sql(principal, name, budget, sql)
                            .await?;
                        return Ok(rid);
                    }
                    Some(rid)
                }
                None => None,
            };
            let packed = compression::pack_bounded(bytes, -1, budget.packed_output_ceiling())
                .map_err(compression_failure)?;
            // The envelope is stored, and its bind value is retained until the write ends.
            budget.charge_stored(packed.len())?;
            budget.charge_decoded(packed.len())?;
            let size = Value::Integer(bytes.len() as i64);
            if let Some(rid) = rid {
                // An orphan, a delta or a required typed record that waits on this RID needs
                // a crosslink that this build lacks, so the put refuses to fulfill it.
                let dependents = self
                    .query_bound_work(
                        DEPENDENT_ROWS,
                        vec![Value::Integer(rid), Value::Text(name.into())],
                        1,
                        sql,
                        budget,
                    )
                    .await?;
                if !dependents.is_empty() {
                    return Err(StorageError::state(
                        "required dependent crosslink unavailable",
                    ));
                }
                let rid = Value::Integer(rid);
                self.execute_bound("DELETE FROM delta WHERE rid=?1", vec![rid.clone()])
                    .await?;
                self.execute_bound(
                    "UPDATE blob SET size=?1,content=?2 WHERE rid=?3",
                    vec![size, Value::Blob(packed), rid.clone()],
                )
                .await?;
                self.execute_bound("DELETE FROM phantom WHERE rid=?1", vec![rid])
                    .await?;
            } else {
                self.execute_bound(
                    "INSERT INTO blob(size,uuid,content) VALUES(?1,?2,?3)",
                    vec![size, Value::Text(name.into()), Value::Blob(packed)],
                )
                .await?;
            }
            let rows = self
                .query_bound_work(RID_ROW, named(), 1, sql, budget)
                .await?;
            let new = Value::Integer(i64::from(rid.is_none()));
            let rid = stored_rid(&rows)?;
            self.execute_bound(LEDGER_PRIVATE_INSERT, vec![Value::Integer(rid), new])
                .await?;
            self.execute_bound(LEDGER_INSERT, vec![Value::Integer(rid)])
                .await?;
            Ok(rid)
        }
        .await;
        self.record(result)
    }
    /// Reconstruct under the same validated owner and finite operation budget.
    /// # Arguments
    /// * `principal` - Sealed local repository and owner binding.
    /// * `name` - Full native content hash to verify.
    /// * `limits` - Explicit finite bounds for this operation.
    /// # Returns
    /// Owned reconstructed bytes with verified size and hash.
    /// # Errors
    /// Rejects invalid policy, absent or shunned content, corrupt chains, limits and SQL failures.
    pub(super) async fn read_owner_content(
        &mut self,
        principal: &super::policy::Principal,
        name: &str,
        limits: Limits,
    ) -> Result<Vec<u8>, StorageError> {
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        let new_budget = Budget::new(limits);
        let mut budget = self.record(new_budget)?;
        self.read_owner_content_budget(principal, name, &mut budget)
            .await
    }
    /// Read verified content using one caller-owned aggregate allowance.
    /// # Arguments
    /// * `principal` - Sealed local owner binding.
    /// * `name` - Native full content identity.
    /// * `budget` - Aggregate stored and decoded allowances retained by the caller.
    /// # Returns
    /// Owned authenticated reconstructed bytes.
    /// # Errors
    /// Rejects invalid policy, unavailable content, corrupt chains, exhausted allowances and SQL failures.
    pub(super) async fn read_owner_content_budget(
        &mut self,
        principal: &super::policy::Principal,
        name: &str,
        budget: &mut Budget,
    ) -> Result<Vec<u8>, StorageError> {
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        let result = async {
            self.validate_principal(principal).await?;
            self.read_chain(name, budget, &mut SqlMeter::Unmetered)
                .await
        }
        .await;
        self.record(result)
    }
    /// Read verified content with one caller-owned budget, and charge every result to the
    /// operation's SQL allowance.
    ///
    /// The route admits only the newest catalog, through
    /// [`Self::validate_principal_with_sql`].
    /// # Arguments
    /// * `principal` - Sealed local owner binding.
    /// * `name` - Native full content identity.
    /// * `budget` - Aggregate stored and decoded allowances retained by the caller.
    /// * `sql` - The operation's remaining SQL rows and payload bytes.
    /// # Returns
    /// Owned authenticated reconstructed bytes.
    /// # Errors
    /// Rejects invalid policy, unavailable content, corrupt chains, exhausted allowances and SQL failures.
    pub(super) async fn read_owner_content_budget_with_sql(
        &mut self,
        principal: &Principal,
        name: &str,
        budget: &mut Budget,
        sql: &mut SqlWork,
    ) -> Result<Vec<u8>, StorageError> {
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        let result = async {
            self.validate_principal_with_sql(principal, sql, budget)
                .await?;
            self.read_chain(name, budget, &mut SqlMeter::Metered(sql))
                .await
        }
        .await;
        self.record(result)
    }
    /// Run one query of a chain read, metered or not.
    /// # Arguments
    /// * `sql` - Fixed query text.
    /// * `args` - Its bound values.
    /// * `columns` - The columns of its result.
    /// * `meter` - The SQL ledger of the read, if any.
    /// * `budget` - The operation's content budget.
    /// # Returns
    /// The rows of the result.
    /// # Errors
    /// Refuses exhausted allowances and SQL failures.
    async fn chain_query(
        &mut self,
        sql: &str,
        args: Vec<Value>,
        columns: usize,
        meter: &mut SqlMeter<'_>,
        budget: &mut Budget,
    ) -> Result<Vec<Vec<Value>>, StorageError> {
        match meter {
            SqlMeter::Unmetered => self.query_bound(sql, args).await,
            SqlMeter::Metered(work) => {
                self.query_bound_work(sql, args, columns, work, budget)
                    .await
            }
        }
    }
    /// Load and unpack the stored envelope of one link of a chain.
    ///
    /// The owned copy of the envelope and the unpacked bytes are both charged.
    /// # Arguments
    /// * `link` - The link, whose stored length the read already charged.
    /// * `budget` - The operation's content budget.
    /// * `meter` - The SQL ledger of the read, if any.
    /// # Returns
    /// The unpacked bytes: full content, or the instructions of a delta.
    /// # Errors
    /// Refuses an absent or malformed payload, a bad envelope and exhausted allowances.
    async fn chain_payload(
        &mut self,
        link: &ChainLink,
        budget: &mut Budget,
        meter: &mut SqlMeter<'_>,
    ) -> Result<Vec<u8>, StorageError> {
        // A length that does not fit refuses as a decoded total over its ceiling.
        budget.charge_decoded(usize::try_from(link.length).unwrap_or(usize::MAX))?;
        let rows = self
            .chain_query(
                PAYLOAD_ROW,
                vec![Value::Integer(link.rid)],
                1,
                meter,
                budget,
            )
            .await?;
        budget.unpack(payload(&rows)?)
    }
    /// Charge and verify the reconstructed bytes of one link.
    /// # Arguments
    /// * `link` - The stored row of the link.
    /// * `bytes` - Its reconstructed bytes.
    /// * `budget` - The operation's content budget.
    /// # Returns
    /// Success when the size and the name of the row match the bytes.
    /// # Errors
    /// Refuses exhausted decoded work, a size mismatch and a hash mismatch.
    fn check_link(
        &mut self,
        link: &ChainLink,
        bytes: &[u8],
        budget: &mut Budget,
    ) -> Result<(), StorageError> {
        budget.charge_decoded(bytes.len())?;
        if link.size as u64 != bytes.len() as u64 {
            return Err(StorageError::state("native content size mismatch"));
        }
        self.verify_content_name(&link.hash, bytes)
    }
    /// Read one stored artifact, full or a Fossil delta, and verify it.
    ///
    /// Every read of stored content goes through this method. It walks from the named
    /// artifact through its delta sources to a full artifact, or to an artifact that the
    /// operation already reconstructed. The walk reads only the row of each link, so it
    /// holds one row for each link and no envelope. Then it applies the deltas from that
    /// artifact back to the named one, and loads one envelope at a time. It checks the
    /// size and the name of every link, so a wrong intermediate fails the read.
    ///
    /// A link that comes back to an earlier link of the same walk is a loop, and the
    /// read refuses it. A shunned, missing or phantom link and a link whose size is over
    /// the output ceiling fail before any envelope is loaded. The read keeps every
    /// eighth intermediate and the result in the cache of `budget`, as `content_get` of
    /// Fossil keeps every eighth.
    ///
    /// The cost of one read is one delta application and one hash for each link, and
    /// its memory holds the source, one delta and the output. A chain has no ceiling on
    /// its length, as in Fossil.
    /// # Arguments
    /// * `name` - Native full name of the artifact.
    /// * `budget` - The operation's content budget and cache.
    /// * `meter` - The SQL ledger of the read, if any.
    /// # Returns
    /// The verified bytes of the artifact.
    /// # Errors
    /// Refuses unavailable content, a loop, a corrupt row, envelope or delta, a size or
    /// hash mismatch, exhausted allowances and SQL failures.
    pub(super) async fn read_chain(
        &mut self,
        name: &str,
        budget: &mut Budget,
        meter: &mut SqlMeter<'_>,
    ) -> Result<Vec<u8>, StorageError> {
        budget.visited.clear();
        let max_output = u64::from(budget.limits.max_output_bytes);
        let mut links = Vec::new();
        let mut wanted = name.to_owned();
        let mut output = loop {
            let rows = self
                .chain_query(CHAIN_ROW, vec![Value::Text(wanted)], 5, meter, budget)
                .await?;
            let link = chain_link(&rows)?;
            if link.size as u64 > max_output {
                return Err(StorageError::state("content output limit"));
            }
            budget.enter(link.rid, link.length)?;
            if let Some(bytes) = budget.recall(&link)? {
                break bytes;
            }
            let Some(source) = link.source else {
                let bytes = self.chain_payload(&link, budget, meter).await?;
                self.check_link(&link, &bytes, budget)?;
                budget.remember(&link, &bytes);
                break bytes;
            };
            let rows = self
                .chain_query(NAME_ROW, vec![Value::Integer(source)], 1, meter, budget)
                .await?;
            wanted = baseline_name(&rows)?;
            links.push(link);
        };
        let count = links.len();
        for (step, link) in links.into_iter().rev().enumerate() {
            let delta = self.chain_payload(&link, budget, meter).await?;
            let limits = crate::delta::Limits {
                max_output_bytes: budget.delta_output_ceiling(),
            };
            output = crate::delta::apply(&output, &delta, limits).map_err(delta_failure)?;
            drop(delta);
            self.check_link(&link, &output, budget)?;
            if (step + 1) % CACHE_STEP == 0 || step + 1 == count {
                budget.remember(&link, &output);
            }
        }
        Ok(output)
    }
    /// Read a stored artifact for the private-recording family under its shared ledger.
    ///
    /// It reads a full artifact or a delta through [`Self::read_chain`].
    /// # Arguments
    /// * `principal` - Sealed owner binding reauthenticated under this ledger.
    /// * `name` - Exact native SHA-1 or SHA3-256 lowercase identity.
    /// * `budget` - Whole-operation stored and decoded work.
    /// # Returns
    /// Complete verified bytes with all SQL materialization and hash work charged.
    /// # Errors
    /// Refuses malformed identity, policy, unavailable or corrupt content, loops and
    /// exhausted work.
    pub(super) async fn read_recording_content_budget(
        &mut self,
        principal: &super::policy::Principal,
        name: &str,
        budget: &mut Budget,
    ) -> Result<Vec<u8>, StorageError> {
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        let result = async {
            if !matches!(name.len(), 40 | 64)
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            {
                return Err(StorageError::state("recording content name invalid"));
            }
            self.validate_recording_principal_budgeted(principal, budget)
                .await?;
            // Scalar output and bind storage are bounded before asking for any payload.
            // The name holds 40 or 64 bytes, so this cannot overflow.
            budget.charge_decoded(name.len() * 2 + 1024)?;
            // When `gos v purge` removed the bytes of a version, `g_purged` names it, and a
            // read that reaches it refuses with `PATH: purged on DATE`. `cat` and `diff` name
            // the purge before they read, through `purge_time` of `purge.rs`.
            if let [row] = self
                .query_bound(PURGED_ROW, vec![Value::Text(name.into())])
                .await?
                .as_slice()
                && let [Value::Text(path), Value::Text(at)] = row.as_slice()
            {
                return Err(StorageError::state(format!("{path}: purged on {at}")));
            }
            self.read_chain(name, budget, &mut SqlMeter::Unmetered)
                .await
        }
        .await;
        self.record(result)
    }

    /// Prove every stored artifact, full or a delta, as `rebuild_step` of Fossil reads them.
    ///
    /// Four checks of the `delta` table come first. Each `srcid` is an integer. Each
    /// `rid` and each `srcid` names a row of `blob` that is not a phantom. No artifact
    /// that is not private has a private source, the rule of `content_deltify` in Fossil
    /// and of the synchronization contract. Then the proof reads each full artifact, and
    /// from it each artifact stored as a delta against it, outward. It checks the size
    /// and the name of each one. A delta row that no walk from a full artifact reaches
    /// belongs to a loop, and the proof refuses it.
    ///
    /// Each artifact is decoded and hashed once, so the cost is linear in the decoded
    /// bytes of all the artifacts and in the rows. The walk uses no recursion. It reads
    /// the full artifacts and the deltas of each source in pages of 256 rows, so it holds
    /// no list of every row.
    ///
    /// The walk keeps the bytes of a source while one of its deltas waits, as the
    /// recursion of `rebuild_step` does, but at most [`PROOF_HELD_BYTES`] of them
    /// besides the source of the next delta. Over that ceiling it drops the bytes of the
    /// sources that wait longest, and reads such a source again through
    /// [`Self::read_chain`] when its next delta comes. So a tree of deltas holds about
    /// one level of the tree, and not each level at once.
    /// # Arguments
    /// * `budget` - The operation's content budget, which bounds each artifact.
    /// # Returns
    /// The number of artifacts stored as a delta.
    /// # Errors
    /// Refuses each failed check with its fixed message, a corrupt row, envelope or
    /// delta, a size or hash mismatch, exhausted allowances and SQL failures.
    pub(super) async fn prove_content_storage(
        &mut self,
        budget: &mut Budget,
    ) -> Result<u64, StorageError> {
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        let result = async {
            for (sql, refusal) in DELTA_CHECKS {
                if self.query_bound(sql, vec![]).await? != vec![vec![Value::Integer(0)]] {
                    return Err(StorageError::state(refusal));
                }
            }
            let mut proven = 0_u64;
            let mut after = 0_i64;
            loop {
                let page = self
                    .query_bound(FULL_ROOTS, vec![Value::Integer(after)])
                    .await?;
                if page.is_empty() {
                    break;
                }
                for row in page {
                    let rid = proof_rid(&row)?;
                    after = rid;
                    let bytes = self.prove_artifact(rid, None, budget).await?;
                    proven += self.prove_deltas(rid, bytes, budget).await?;
                }
            }
            let deltas = self.query_bound(DELTA_COUNT, vec![]).await?;
            if deltas != vec![vec![Value::Integer(proven as i64)]] {
                return Err(StorageError::state("content delta cycle"));
            }
            Ok(proven)
        }
        .await;
        self.record(result)
    }
    /// Prove every artifact stored as a delta below one proven full artifact.
    ///
    /// The walk visits the tree of deltas depth first, and the deltas of one source
    /// from the highest RID down, as the stack of the earlier proof did. Each source
    /// on the stack keeps its bytes until [`PROOF_HELD_BYTES`] is passed. Then the
    /// sources lowest on the stack drop their bytes, and a later delta reads them again
    /// through [`Self::read_chain`].
    /// # Arguments
    /// * `root` - The proven full artifact.
    /// * `bytes` - Its verified bytes.
    /// * `budget` - The operation's content budget.
    /// # Returns
    /// The number of deltas proven.
    /// # Errors
    /// Refuses a corrupt row, envelope or delta, a size or hash mismatch, exhausted
    /// allowances and SQL failures.
    async fn prove_deltas(
        &mut self,
        root: i64,
        bytes: Vec<u8>,
        budget: &mut Budget,
    ) -> Result<u64, StorageError> {
        let mut proven = 0_u64;
        let mut stack: Vec<WaitingSource> = Vec::new();
        let mut held = 0_usize;
        self.push_source(root, bytes, &mut stack, &mut held).await?;
        while let Some(top) = stack.last_mut() {
            let Some(rid) = top.children.pop() else {
                // The page is done; read the next page, or leave the source.
                // The first page has no bound, so a delta at the largest RID is read.
                let page = match top.before {
                    None => {
                        self.query_bound(DELTA_CHILDREN_FIRST, vec![Value::Integer(top.rid)])
                            .await?
                    }
                    Some(before) => {
                        self.query_bound(
                            DELTA_CHILDREN,
                            vec![Value::Integer(top.rid), Value::Integer(before)],
                        )
                        .await?
                    }
                };
                if page.is_empty() {
                    if let Some(source) = stack.pop().and_then(|source| source.bytes) {
                        held -= source.len();
                    }
                    continue;
                }
                for row in page.iter().rev() {
                    top.children.push(proof_rid(row)?);
                }
                top.before = top.children.first().copied().or(top.before);
                continue;
            };
            if top.bytes.is_none() {
                let rows = self
                    .query_bound(NAME_ROW, vec![Value::Integer(top.rid)])
                    .await?;
                let name = baseline_name(&rows)?;
                let bytes = self
                    .read_chain(&name, budget, &mut SqlMeter::Unmetered)
                    .await?;
                held += bytes.len();
                top.bytes = Some(bytes);
            }
            let base = top.bytes.as_deref().unwrap_or_default();
            let bytes = self.prove_artifact(rid, Some(base), budget).await?;
            proven += 1;
            self.push_source(rid, bytes, &mut stack, &mut held).await?;
        }
        Ok(proven)
    }
    /// Put a proven artifact on the stack of sources, when deltas are stored against it.
    ///
    /// After the push, the sources lowest on the stack drop their bytes while the
    /// stack holds more than [`PROOF_HELD_BYTES`]. The source on top keeps its bytes.
    /// # Arguments
    /// * `rid` - The proven artifact.
    /// * `bytes` - Its verified bytes.
    /// * `stack` - The sources whose deltas wait.
    /// * `held` - The bytes that the stack holds.
    /// # Returns
    /// Success after the push, or at once when no delta has this source.
    /// # Errors
    /// Refuses SQL failures.
    async fn push_source(
        &mut self,
        rid: i64,
        bytes: Vec<u8>,
        stack: &mut Vec<WaitingSource>,
        held: &mut usize,
    ) -> Result<(), StorageError> {
        let any = self
            .query_bound(DELTA_ANY, vec![Value::Integer(rid)])
            .await?;
        if any != vec![vec![Value::Integer(1)]] {
            return Ok(());
        }
        *held += bytes.len();
        stack.push(WaitingSource {
            rid,
            before: None,
            children: Vec::new(),
            bytes: Some(bytes),
        });
        let top = stack.len() - 1;
        for source in &mut stack[..top] {
            if *held <= PROOF_HELD_BYTES {
                break;
            }
            if let Some(bytes) = source.bytes.take() {
                *held -= bytes.len();
            }
        }
        Ok(())
    }
    /// Read one artifact for the proof, apply it to its source when it is a delta, and
    /// verify it.
    ///
    /// It reads the size, the name and the length of the stored envelope first, and
    /// refuses a size over the output ceiling and an envelope over the stored ceiling
    /// before it loads the envelope.
    /// # Arguments
    /// * `rid` - The artifact.
    /// * `source` - The verified bytes of its delta source, or `None` for a full artifact.
    /// * `budget` - The operation's content budget, which bounds the artifact.
    /// # Returns
    /// The verified bytes of the artifact.
    /// # Errors
    /// Refuses a malformed row, an envelope or output over its ceiling, a bad envelope
    /// or delta, a size or hash mismatch, and SQL failures.
    async fn prove_artifact(
        &mut self,
        rid: i64,
        source: Option<&[u8]>,
        budget: &mut Budget,
    ) -> Result<Vec<u8>, StorageError> {
        let rows = self
            .query_bound(PROOF_ROW, vec![Value::Integer(rid)])
            .await?;
        let [row] = rows.as_slice() else {
            return Err(StorageError::state("content unavailable"));
        };
        let [
            Value::Integer(size),
            Value::Text(hash),
            Value::Integer(length),
            Value::Text(kind),
        ] = row.as_slice()
        else {
            return Err(StorageError::state("corrupt native content row"));
        };
        if kind != "blob" {
            return Err(StorageError::state("corrupt native content row"));
        }
        if *size as u64 > u64::from(budget.limits.max_output_bytes) {
            return Err(StorageError::state("content output limit"));
        }
        // A length that does not fit refuses as an envelope over the stored ceiling.
        budget.charge_stored(usize::try_from(*length).unwrap_or(usize::MAX))?;
        let rows = self
            .query_bound(PAYLOAD_ROW, vec![Value::Integer(rid)])
            .await?;
        let packed = payload(&rows)?;
        same_length(packed, *length)?;
        let unpacked = budget.unpack(packed)?;
        drop(rows);
        let bytes = match source {
            None => unpacked,
            Some(source) => {
                let limits = crate::delta::Limits {
                    max_output_bytes: budget.delta_output_ceiling(),
                };
                crate::delta::apply(source, &unpacked, limits).map_err(delta_failure)?
            }
        };
        budget.charge_decoded(bytes.len())?;
        if *size as u64 != bytes.len() as u64 {
            return Err(StorageError::state("native content size mismatch"));
        }
        self.verify_content_name(hash, &bytes)?;
        Ok(bytes)
    }

    /// Decode and verify one complete full-byte row through the operation latch.
    /// # Arguments
    /// * `name` - Full native content hash to verify.
    /// * `size` - Expected exact reconstructed length.
    /// * `packed` - Native compressed envelope.
    /// * `limits` - Explicit finite bounds for this operation.
    /// # Returns
    /// Owned full bytes with verified size and hash.
    /// # Errors
    /// Rejects envelope errors, decoded limits, size or hash mismatch, or a prior latched failure.
    pub(super) fn decode_full_content(
        &mut self,
        name: &str,
        size: i64,
        packed: &[u8],
        limits: Limits,
    ) -> Result<Vec<u8>, StorageError> {
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        let result = (|| {
            let mut budget = Budget::new(limits)?;
            budget.enter(1, packed.len() as u64)?;
            let bytes = budget.unpack(packed)?;
            if size < 0 || size as u64 != bytes.len() as u64 {
                return Err(StorageError::state("native content size mismatch"));
            }
            self.verify_content_name(name, &bytes)?;
            Ok(bytes)
        })();
        self.record(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{content_hash, storage::LocalStore};

    /// A payload must have the length that the row of the proof gave.
    #[test]
    fn a_payload_of_another_length_is_refused() {
        same_length(b"abc", 3).unwrap();
        assert_eq!(
            same_length(b"abc", 4).unwrap_err().operation,
            "corrupt native content row"
        );
    }
    fn limits() -> Limits {
        Limits {
            max_stored_bytes: 1024,
            max_output_bytes: 16,
            max_total_stored_bytes: 4096,
            max_total_decoded_bytes: 64,
        }
    }
    fn name(bytes: &[u8]) -> String {
        content_hash::hex(&content_hash::sha3(bytes, 256).unwrap())
    }

    #[test]
    fn owned_identity_decoder_rejects_duplicate_and_wrong_type_rows() {
        use libsql::Value;
        assert!(content_identity(&[vec![Value::Text("1".into()), Value::Integer(0)]]).is_err());
        assert!(
            content_identity(&[
                vec![Value::Integer(1), Value::Integer(0)],
                vec![Value::Integer(2), Value::Integer(0)]
            ])
            .is_err()
        );
    }
    #[tokio::test]
    async fn native_envelope_exceptions_and_exact_repository_validation() {
        for bytes in [b"".as_slice(), b"abc".as_slice()] {
            let mut packed = compression::pack(bytes, -1).unwrap();
            packed[..4].copy_from_slice(&16_u32.to_be_bytes());
            packed.extend_from_slice(b"native trailing bytes");
            let mut store = LocalStore::open_inner(":memory:", false).await.unwrap();
            let mut tx = store.begin_write().await.unwrap();
            assert_eq!(
                tx.decode_full_content(&name(bytes), bytes.len() as i64, &packed, limits())
                    .unwrap(),
                bytes
            );
            tx.commit().await.unwrap();
        }
        for packed in [vec![], vec![0, 0, 0, 0], vec![0, 0, 0, 1, 0xff]] {
            let mut store = LocalStore::open_inner(":memory:", false).await.unwrap();
            let mut tx = store.begin_write().await.unwrap();
            assert!(
                tx.decode_full_content(&name(b""), 0, &packed, limits())
                    .is_err()
            );
            assert!(tx.commit().await.is_err());
        }
    }
    #[tokio::test]
    async fn exact_size_failure_latches_all_content_helpers() {
        let mut store = LocalStore::open_inner(":memory:", false).await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        let packed = compression::pack(b"abc", -1).unwrap();
        let error = tx
            .decode_full_content(&name(b"abc"), 4, &packed, limits())
            .unwrap_err();
        assert!(error.operation.contains("size mismatch"));
        let principal = super::super::policy::Principal {
            repository: "not-authority".into(),
            owner: "not-authority".into(),
        };
        assert_eq!(
            tx.put_private_file_content(&principal, &name(b"abc"), b"abc", limits())
                .await
                .unwrap_err()
                .operation,
            error.operation
        );
        assert_eq!(
            tx.read_owner_content(&principal, &name(b"abc"), limits())
                .await
                .unwrap_err()
                .operation,
            error.operation
        );
        assert_eq!(
            tx.decode_full_content(&name(b"abc"), 3, &packed, limits())
                .unwrap_err()
                .operation,
            error.operation
        );
        assert_eq!(tx.commit().await.unwrap_err().operation, error.operation);
    }
    #[test]
    fn exact_budget_boundaries_and_cycles() {
        let mut budget = Budget::new(limits()).unwrap();
        for rid in 1..=4 {
            budget.enter(rid, 1024).unwrap();
        }
        assert!(budget.enter(5, 1).is_err());
        assert!(budget.enter(1, 0).is_err());
        budget.charge_decoded(64).unwrap();
        assert!(budget.charge_decoded(1).is_err());
        let mut budget = Budget::new(limits()).unwrap();
        assert!(budget.enter(1, 1025).is_err());
        assert!(
            Budget::new(Limits {
                max_stored_bytes: 0,
                ..limits()
            })
            .is_err()
        );
    }
    /// A prior transaction failure takes precedence over later invalid content allowances.
    #[tokio::test]
    async fn owner_content_read_preserves_first_failure_before_invalid_budget() {
        let mut store = LocalStore::open_inner(":memory:", false).await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        let first = tx
            .record::<()>(Err(StorageError::caused(
                "first",
                std::io::Error::from_raw_os_error(13),
            )))
            .unwrap_err();
        let principal = super::super::policy::Principal {
            repository: "not-authority".into(),
            owner: "not-authority".into(),
        };
        let invalid = Limits {
            max_stored_bytes: 0,
            ..limits()
        };
        let error = tx
            .read_owner_content(&principal, &name(b"abc"), invalid)
            .await
            .unwrap_err();
        assert_eq!(error.operation, first.operation);
        assert_eq!(
            std::error::Error::source(&error)
                .unwrap()
                .downcast_ref::<std::io::Error>()
                .unwrap()
                .raw_os_error(),
            Some(13)
        );
        let terminal = tx.commit().await.unwrap_err();
        assert_eq!(terminal.operation, first.operation);
        assert_eq!(
            std::error::Error::source(&terminal)
                .unwrap()
                .downcast_ref::<std::io::Error>()
                .unwrap()
                .raw_os_error(),
            Some(13)
        );
    }

    /// New packed outputs share stored work with reads without consuming chain slots.
    #[test]
    fn packed_outputs_share_stored_ledger_without_resetting_traversal() {
        let mut budget = Budget::new(Limits {
            max_stored_bytes: 4,
            max_total_stored_bytes: 10,
            ..limits()
        })
        .unwrap();
        budget.enter(1, 3).unwrap();
        budget.charge_stored(4).unwrap();
        assert_eq!(budget.stored, 7);
        assert_eq!(budget.packed_output_ceiling(), 3);
        assert_eq!(budget.visited.iter().copied().collect::<Vec<_>>(), [1]);
        assert!(budget.charge_stored(5).is_err());
        assert_eq!(budget.stored, 7);
        budget.charge_stored(3).unwrap();
        assert_eq!(budget.stored, 10);
        assert_eq!(budget.packed_output_ceiling(), 0);
        assert!(budget.charge_stored(1).is_err());
        assert_eq!(budget.stored, 10);
        assert!(budget.enter(1, 0).is_err());
        assert_eq!(budget.limits.max_total_stored_bytes, 10);
    }

    /// Repeated verified reads reset traversal identity while retaining both aggregate byte counters.
    #[tokio::test]
    async fn cumulative_content_budget_retains_charges_across_verified_reads() {
        use crate::storage::{CreateOptions, LocalOwnerRepository};
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("repo");
        let repository = "0123456789abcdef0123456789abcdef01234567";
        let mut owner = LocalOwnerRepository::create(
            &path,
            CreateOptions {
                repository_id: repository,
                owner_id: "owner",
                checkout_id: "checkout",
                checkout_root: temp.path(),
                date: b"2026-11-18T00:00:00.000",
                user: b"Owner",
                content_limits: Limits {
                    max_stored_bytes: 4096,
                    max_output_bytes: 4096,
                    max_total_stored_bytes: 8192,
                    max_total_decoded_bytes: 16384,
                },
                parse_limits: crate::artifact::ParseLimits {
                    input_bytes: 4096,
                    cards: 16,
                    owned_bytes: 16384,
                    entries: 64,
                },
            },
        )
        .await
        .unwrap();
        let bytes = b"owner bytes";
        let hash = name(bytes);
        owner
            .put_private_file_content(&hash, bytes, limits())
            .await
            .unwrap();
        drop(owner);
        let stored = compression::pack(bytes, -1).unwrap().len() as u64;
        let length = bytes.len() as u64;
        // The first read charges the owned envelope, the unpacked bytes and the verified
        // output. The second finds the bytes in the cache and charges only their copy.
        let mut budget = Budget::new(Limits {
            max_stored_bytes: stored,
            max_total_stored_bytes: stored * 4,
            max_total_decoded_bytes: stored + 4 * length - 1,
            ..limits()
        })
        .unwrap();
        let principal = super::super::policy::Principal {
            repository: repository.into(),
            owner: "owner".into(),
        };
        let mut store = LocalStore::open(&path).await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        for (reads, decoded) in [(1, stored + 2 * length), (2, stored + 3 * length)] {
            assert_eq!(
                tx.read_owner_content_budget(&principal, &hash, &mut budget)
                    .await
                    .unwrap(),
                bytes
            );
            assert_eq!(budget.stored, stored * reads);
            assert_eq!(budget.decoded, decoded);
            assert_eq!(budget.visited.len(), 1);
        }
        let first = tx
            .read_owner_content_budget(&principal, &hash, &mut budget)
            .await
            .unwrap_err();
        assert_eq!(first.operation, "total decoded content limit");
        // The refused copy charges nothing, and the stored envelope stays charged.
        assert_eq!(budget.decoded, stored + 3 * length);
        assert_eq!(budget.stored, stored * 3);
        let terminal = tx.commit().await.unwrap_err();
        assert_eq!(terminal.operation, first.operation);
    }
    /// Invalid names latch before any SQL, and a later valid name preserves that first refusal.
    #[tokio::test]
    async fn recording_content_name_failure_preserves_the_transaction_latch() {
        for invalid in [
            "bad".to_owned(),
            "A".repeat(40),
            "g".repeat(64),
            format!("{}\0", "a".repeat(39)),
        ] {
            let mut store = LocalStore::open_inner(":memory:", false).await.unwrap();
            let mut tx = store.begin_write().await.unwrap();
            let principal = crate::storage::policy::Principal {
                repository: "0".repeat(40),
                owner: "owner".into(),
            };
            let mut budget = Budget::new(limits()).unwrap();
            let first = tx
                .read_recording_content_budget(&principal, &invalid, &mut budget)
                .await
                .unwrap_err();
            assert_eq!(first.operation, "recording content name invalid");
            let later = tx
                .read_recording_content_budget(&principal, &name(b"abc"), &mut budget)
                .await
                .unwrap_err();
            assert_eq!(later.operation, first.operation);
            assert_eq!(budget.decoded, 0);
            assert_eq!(tx.commit().await.unwrap_err().operation, first.operation);
        }
    }

    #[test]
    /// A shared surface is charged once per admission, and later only by its growth.
    fn reserved_surfaces_charge_once_per_admission() {
        let wide = Limits {
            max_total_decoded_bytes: 100,
            ..limits()
        };
        let mut budget = Budget::new(wide).unwrap();
        budget.charge_reserved("text", 30).unwrap();
        assert_eq!(budget.decoded(), 30);
        budget.charge_reserved("text", 30).unwrap();
        budget.charge_reserved("text", 10).unwrap();
        assert_eq!(budget.decoded(), 30);
        budget.charge_reserved("text", 40).unwrap();
        assert_eq!(budget.decoded(), 40);
        budget.charge_reserved("schema", 20).unwrap();
        assert_eq!(budget.decoded(), 60);
        budget.begin_admission();
        budget.charge_reserved("text", 40).unwrap();
        assert_eq!(budget.decoded(), 100);
        // A refused growth charges nothing and keeps the held reservation.
        let refused = budget.charge_reserved("schema", 21).unwrap_err();
        assert_eq!(refused.operation, "total decoded content limit");
        assert_eq!(budget.decoded(), 100);
        // Nothing of the refused schema reservation is held, so one more byte refuses.
        assert!(budget.charge_reserved("schema", 1).is_err());
        budget.charge_reserved("text", 40).unwrap();
        assert_eq!(budget.decoded(), 100);
    }
}

#[cfg(test)]
#[path = "../../tests/support/storage_content_metered.rs"]
mod metered_tests;

#[cfg(test)]
#[path = "../../tests/support/storage_content_chains.rs"]
mod chain_tests;
