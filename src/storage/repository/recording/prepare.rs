//! Read, hash and compress the files of a commit before its write transaction.
//!
//! A commit that reads its files inside the write transaction holds the write lock of
//! SQLite while it reads, hashes and compresses them, and while it makes the delta of
//! each old version. Every other writer waits for that lock, and gives up after the
//! busy timeout. [`LocalOwnerRepository::prepare_commit`] does that work first, in a
//! read transaction that takes no write lock.
//!
//! The result is a cache and decides nothing. Each prepared file keeps the facts that
//! its read saw. They are the size, the times, the inode, the mode and the identity
//! of each folder on its path.
//!
//! A prepared delta is keyed by the names of its two artifacts, and each name fixes
//! the bytes. The write transaction then makes every decision of the commit from its
//! own rows, as a commit with no preparation does, and takes a prepared result in
//! place of a read. The final
//! recheck of the commit proves that each prepared file kept its facts to the end of
//! the transaction. When a file did not, the commit rolls back and runs again without the
//! cache.
//!
//! The compressed bytes wait in a spool file with no name, in the folder of the
//! repository, so memory follows the largest file, as it does without the cache.
//!
//! ## Recommendations
//! Keep every check of the commit in its transaction. Add here only work whose result
//! the transaction can key by facts that it checks.
use super::super::recorded_history::{bounded_rows, native_name};
use super::super::tracking::{TrackingLimits, capture};
use super::super::{AdmissionLimits, CheckoutView, LocalOwnerRepository, StorageError, signature};
use crate::storage::content::deltify::{DELTA_FLOOR, ReadyDeltas, delta_envelope, pack};
use crate::storage::{WriteTransaction, content::Budget};
use libsql::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::Path;

/// A `Region` names the bytes of one envelope in the spool.
pub(super) struct Region {
    /// The first byte.
    pub(super) offset: u64,
    /// The count of bytes.
    pub(super) len: usize,
    /// The CRC-32 of the bytes, which the read checks.
    pub(super) crc: u32,
}

/// Give the refusal of a failed write, read or allocation of the spool.
/// # Arguments
/// * `error` - The failure of the system.
/// # Returns
/// The refusal.
fn spool_error<E: std::error::Error + Send + Sync + 'static>(error: E) -> StorageError {
    StorageError::caused("commit spool", error)
}

/// A `Spool` holds the envelopes of one commit in a file with no name.
pub(super) struct Spool {
    /// The open file, which no other process can open by a name.
    pub(super) file: File,
    /// The end of the bytes written.
    end: u64,
}

impl Spool {
    /// Make a spool in a folder, as a file with no name.
    ///
    /// On Linux the file is made with `O_TMPFILE`, so it never has a name. Elsewhere it
    /// is made with a new name of mode 0600 and the name is removed at once.
    /// # Arguments
    /// * `folder` - The folder of the repository, on the disk that stores the bytes.
    /// # Returns
    /// The empty spool.
    /// # Errors
    /// Gives the failure of the system.
    pub(super) fn create(folder: &Path) -> std::io::Result<Self> {
        use std::os::unix::fs::OpenOptionsExt;
        #[cfg(target_os = "linux")]
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .mode(0o600)
            .custom_flags(libc::O_TMPFILE)
            .open(folder)?;
        #[cfg(not(target_os = "linux"))]
        let file = {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |time| time.as_nanos());
            let path = folder.join(format!(".gossil-spool-{}-{nanos}", std::process::id()));
            let file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)?;
            std::fs::remove_file(&path)?;
            file
        };
        Ok(Self { file, end: 0 })
    }

    /// Append bytes.
    /// # Arguments
    /// * `bytes` - The bytes.
    /// # Returns
    /// The region that holds them.
    /// # Errors
    /// Gives the failure of the write.
    pub(super) fn put(&mut self, bytes: &[u8]) -> std::io::Result<Region> {
        self.file.write_all_at(bytes, self.end)?;
        let mut crc = flate2::Crc::new();
        crc.update(bytes);
        let region = Region {
            offset: self.end,
            len: bytes.len(),
            crc: crc.sum(),
        };
        self.end += bytes.len() as u64;
        Ok(region)
    }

    /// Read the bytes of a region back, and check them.
    /// # Arguments
    /// * `region` - The region.
    /// # Returns
    /// The bytes that [`Spool::put`] wrote.
    /// # Errors
    /// Refuses a failed read and bytes whose CRC-32 differs.
    pub(super) fn get(&self, region: &Region) -> Result<Vec<u8>, StorageError> {
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(region.len).map_err(spool_error)?;
        bytes.resize(region.len, 0);
        let read = self.file.read_exact_at(&mut bytes, region.offset);
        read.map_err(spool_error)?;
        let mut crc = flate2::Crc::new();
        crc.update(&bytes);
        if crc.sum() != region.crc {
            return Err(StorageError::state(
                "the spool of the commit changed on the disk; nothing was stored; run the command again",
            ));
        }
        Ok(bytes)
    }
}

/// A `PreparedFile` is what the preparation learned of one tracked file.
pub(super) struct PreparedFile {
    /// The facts of the file when the preparation read or observed it.
    pub(super) stat: capture::Stat,
    /// The native name of the bytes, when the preparation read them.
    pub(super) hash: Option<String>,
    /// The envelope of the bytes, when they differ from the recorded version.
    packed: Option<Region>,
}

/// A `ReadyDelta` is a delta that the preparation made for one pair of artifacts.
struct ReadyDelta {
    /// The size of the older artifact, the target.
    target: usize,
    /// The size of the newer artifact, the source.
    source: usize,
    /// The envelope of the delta, or `None` when it is not smaller or not made.
    packed: Option<Region>,
}

/// `Prepared` holds the work that a commit did before its write transaction.
pub(super) struct Prepared {
    /// The clock of the database before the first file was observed.
    pub(super) began: Value,
    /// Each prepared file, by tracked path.
    files: BTreeMap<String, PreparedFile>,
    /// Each prepared delta, by the names of its target and its source.
    deltas: BTreeMap<(String, String), ReadyDelta>,
    /// The envelopes.
    spool: Spool,
}

impl Prepared {
    /// Take the prepared file of a path, which the commit then uses once.
    /// # Arguments
    /// * `path` - The tracked path.
    /// # Returns
    /// The prepared file, or `None`.
    pub(super) fn take(&mut self, path: &str) -> Option<PreparedFile> {
        self.files.remove(path)
    }

    /// Give the envelope of a prepared file.
    /// # Arguments
    /// * `file` - The prepared file.
    /// # Returns
    /// The envelope, or `None` when the preparation made none.
    /// # Errors
    /// Refuses a spool that cannot be read back.
    pub(super) fn envelope(&self, file: &PreparedFile) -> Result<Option<Vec<u8>>, StorageError> {
        file.packed
            .as_ref()
            .map(|region| self.spool.get(region))
            .transpose()
    }
}

impl PreparedFile {
    /// Say whether the preparation compressed the bytes.
    /// # Returns
    /// True when an envelope waits in the spool.
    pub(super) fn packed(&self) -> bool {
        self.packed.is_some()
    }
}

impl ReadyDeltas for Prepared {
    fn sizes(&self, target: &str, source: &str) -> Option<(usize, usize)> {
        self.deltas
            .get(&(target.to_owned(), source.to_owned()))
            .map(|delta| (delta.target, delta.source))
    }

    fn envelope(&self, target: &str, source: &str) -> Result<Option<Vec<u8>>, StorageError> {
        match self.deltas.get(&(target.to_owned(), source.to_owned())) {
            Some(ReadyDelta {
                packed: Some(region),
                ..
            }) => self.spool.get(region).map(Some),
            _ => Ok(None),
        }
    }
}

/// The tracked row of one path, as the preparation reads it.
struct Row {
    /// The version, 0 for an addition.
    rid: i64,
    /// The recorded modification time.
    mtime: i64,
    /// The recorded inode and change time.
    identity: Option<signature::Identity>,
    /// The size of the recorded version.
    size: Option<i64>,
    /// The name of the recorded version.
    name: Option<String>,
}

impl LocalOwnerRepository {
    /// Read, hash and compress the files of a commit, and make the delta of each old
    /// version, in a read transaction that takes no write lock.
    ///
    /// It reads the tracked rows and the racy stamp in one snapshot, and decides with
    /// the rule of the commit which files to read. Each failure, of the whole pass or of
    /// one file, leaves that work to the transaction of the commit, which then gives
    /// its own refusal.
    /// # Arguments
    /// * `checkout` - Exact owned registration identity.
    /// * `expected` - The view of the checkout that the commit expects.
    /// * `paths` - The tracked paths of the request.
    /// * `hash_every_file` - Whether the commit reads every file.
    /// * `limits` - The ceilings of one file and one artifact.
    /// * `tracking` - The path ceilings.
    /// # Returns
    /// The prepared work, or `None` when the preparation failed.
    pub(super) async fn prepare_commit(
        &mut self,
        checkout: &str,
        expected: &CheckoutView,
        paths: &[&str],
        hash_every_file: bool,
        limits: AdmissionLimits,
        tracking: TrackingLimits,
    ) -> Option<Prepared> {
        let mut tx = self.store.begin_read().await.ok()?;
        let prepared = prepare(
            &mut tx,
            &self.principal,
            (checkout, expected, paths),
            hash_every_file,
            limits,
            tracking,
        )
        .await;
        // A read keeps no change, and a failed end poisons the store, which the commit
        // then reports.
        let ended = tx.rollback().await;
        ended.ok().and(prepared.ok())
    }
}

/// Do the work of [`LocalOwnerRepository::prepare_commit`] in its read transaction.
/// # Arguments
/// * `tx` - The read transaction.
/// * `principal` - The authenticated owner.
/// * `request` - The checkout, its expected view and the tracked paths.
/// * `hash_every_file` - Whether the commit reads every file.
/// * `limits` - The ceilings of one file and one artifact.
/// * `tracking` - The path ceilings.
/// # Returns
/// The prepared work.
/// # Errors
/// Refuses a failure of the pass, of the spool or of SQL.
async fn prepare(
    tx: &mut WriteTransaction<'_>,
    principal: &crate::storage::policy::Principal,
    request: (&str, &CheckoutView, &[&str]),
    hash_every_file: bool,
    limits: AdmissionLimits,
    tracking: TrackingLimits,
) -> Result<Prepared, StorageError> {
    let (checkout, expected, paths) = request;
    let (content, mut work, _) = super::super::verification::proof_ledgers(limits)?;
    let largest = tracking
        .retained_bytes
        .min(u64::from(content.max_output_bytes));
    // The clock comes before the first observation, so the racy stamp that the commit
    // stores counts from before every read, as it does without the preparation.
    let began = super::recording_clock(tx, &mut work).await?;
    // The reads of old versions below check the principal once, here.
    tx.validate_recording_principal_budgeted(principal, &mut work)
        .await?;
    let stamp = tx.racy_stamp(checkout, &mut work).await?;
    let rows = bounded_rows(
        tx,
        "SELECT CAST(v.pathname AS BLOB),v.rid,v.mtime,b.size,v.inode,v.ctime,b.uuid FROM g_vfile v LEFT JOIN blob b ON b.rid=v.rid AND v.rid>0 WHERE v.checkout_id=?1 AND v.deleted=0 ORDER BY v.pathname",
        vec![Value::Text(checkout.into())],
        tracking.paths,
        tracking.path_bytes.saturating_add(256),
        &mut work,
    )
    .await?;
    let wanted: BTreeSet<&str> = paths.iter().copied().collect();
    let root = tx
        .open_tracking_root(checkout, &expected.registered_root, &mut work)
        .await?;
    let protected = tx.tracking_protected_paths()?;
    let protected: Vec<&Path> = protected.iter().map(|p| p.as_path()).collect();
    let guard = tx.tracking_guard(&root)?;
    // The path of the database is absolute, so it names a folder.
    let folder = tx.tracking_database()?.with_file_name("");
    let mut prepared = Prepared {
        began,
        files: BTreeMap::new(),
        deltas: BTreeMap::new(),
        spool: Spool::create(&folder).map_err(spool_error)?,
    };
    let pass = capture::Pass::guarded(&root, &protected, &guard)?;
    for row in rows {
        let [
            Value::Blob(path),
            Value::Integer(rid),
            Value::Integer(mtime),
            size,
            inode,
            ctime,
            name,
        ] = row.as_slice()
        else {
            return Err(StorageError::state("recording tracked shape"));
        };
        let path = std::str::from_utf8(path)
            .ok()
            .filter(|path| wanted.contains(path) && capture::checked_path(path, tracking).is_ok());
        let Some(path) = path else {
            continue;
        };
        let row = Row {
            rid: *rid,
            mtime: *mtime,
            identity: signature::Identity::read(inode, ctime)?,
            size: match size {
                Value::Integer(size) => Some(*size),
                _ => None,
            },
            name: match name {
                Value::Text(name) => Some(name.clone()),
                _ => None,
            },
        };
        let shared = (&pass, protected.as_slice(), tracking, largest);
        // One file that the preparation cannot read is read by the transaction, which
        // gives its own refusal.
        if let Ok(Some(file)) = prepare_file(
            tx,
            &mut prepared,
            shared,
            (path, &row),
            (stamp, hash_every_file),
            &mut work,
        )
        .await
        {
            prepared.files.insert(path.to_owned(), file);
        }
    }
    pass.finish()?;
    Ok(prepared)
}

/// The pass of the preparation, its protected paths, its path ceilings and the largest
/// file that it reads.
type Shared<'p, 'a> = (&'p capture::Pass<'a>, &'p [&'p Path], TrackingLimits, u64);

/// Prepare one tracked file, as the loop of the commit would read it.
///
/// A file with a recorded version is observed first. When the rule of the commit
/// trusts it, the preparation keeps its facts and reads nothing. When the rule wants
/// its bytes, the preparation reads them through the same open and hashes them. A new
/// file, or a file whose bytes differ from its recorded version, is read whole with
/// every check of a capture, hashed and compressed. Then the preparation makes the
/// delta of the recorded version against the new bytes.
/// # Arguments
/// * `tx` - The read transaction, whose principal the caller checked.
/// * `prepared` - The prepared work, whose spool and deltas grow.
/// * `shared` - The pass, the protected paths, the path ceilings and the largest file.
/// * `file` - The tracked path and its row.
/// * `rule` - The racy stamp and whether the commit reads every file.
/// * `work` - The ledger of the preparation.
/// # Returns
/// The prepared file, or `None` for a file that the system does not let the pass open.
/// # Errors
/// Refuses each failure of the read, the hash, the spool or SQL.
async fn prepare_file(
    tx: &mut WriteTransaction<'_>,
    prepared: &mut Prepared,
    shared: Shared<'_, '_>,
    file: (&str, &Row),
    rule: (Option<i64>, bool),
    work: &mut Budget,
) -> Result<Option<PreparedFile>, StorageError> {
    let (pass, protected, tracking, largest) = shared;
    let (path, row) = file;
    let (stamp, hash_every_file) = rule;
    if row.rid > 0
        && let (Some(size), Some(name)) = (row.size, &row.name)
    {
        let trusted = |stat: &capture::Stat| {
            !hash_every_file
                && signature::unchanged(
                    size,
                    row.mtime,
                    row.identity,
                    stamp,
                    signature::Signature {
                        size: stat.size,
                        mtime: stat.mtime,
                        identity: stat.identity,
                    },
                )
        };
        let wanted =
            |stat: &capture::Stat| u64::try_from(size).ok() == Some(stat.size) && !trusted(stat);
        let (stat, read) = pass.observe_and_read(path, tracking, largest, work, wanted)?;
        match read {
            capture::Read::Denied => return Ok(None),
            capture::Read::Skipped if trusted(&stat) => {
                return Ok(Some(PreparedFile {
                    stat,
                    hash: None,
                    packed: None,
                }));
            }
            capture::Read::Bytes(bytes) => {
                let hash = native_name(&bytes, work)?;
                if &hash == name {
                    return Ok(Some(PreparedFile {
                        stat,
                        hash: Some(hash),
                        packed: None,
                    }));
                }
            }
            capture::Read::Skipped => {}
        }
    }
    let mut captured = pass.capture(path, protected, tracking, largest, work)?;
    let bytes = std::mem::take(&mut captured.bytes);
    let hash = native_name(&bytes, work)?;
    let stat = captured.into_stat();
    // Bytes that the repository already holds are not stored again. The transaction
    // reads such a file once more and compares it with the stored version, as it did
    // before the preparation, so it holds no envelope beside the two copies.
    let held = bounded_rows(
        tx,
        "SELECT 1 FROM blob WHERE uuid=?1",
        vec![Value::Text(hash.clone())],
        1,
        16,
        work,
    )
    .await?;
    if row.name.as_deref() == Some(hash.as_str()) || !held.is_empty() {
        return Ok(Some(PreparedFile {
            stat,
            hash: Some(hash),
            packed: None,
        }));
    }
    // An envelope over the stored ceiling of one artifact stays unmade, and the
    // transaction reads the file again and refuses it with its own message.
    let packed = match pack(&bytes, work)? {
        Some(envelope) => Some(prepared.spool.put(&envelope).map_err(spool_error)?),
        None => None,
    };
    // The recorded version is stored in full unless another commit made it a delta. A
    // delta stays as it is in the transaction, so it needs no work here.
    if packed.is_some()
        && row.rid > 0
        && let Some(old) = &row.name
        && !prepared.deltas.contains_key(&(old.clone(), hash.clone()))
        && bounded_rows(
            tx,
            "SELECT 1 FROM delta WHERE rid=?1",
            vec![Value::Integer(row.rid)],
            1,
            16,
            work,
        )
        .await?
        .is_empty()
    {
        let target = tx.recorded_bytes_of_checked_principal(old, work).await?;
        let ready = if target.len() < DELTA_FLOOR || bytes.len() < DELTA_FLOOR {
            None
        } else {
            let envelope = delta_envelope(&bytes, &target, work)?;
            let put = envelope.map(|envelope| prepared.spool.put(&envelope));
            put.transpose().map_err(spool_error)?
        };
        prepared.deltas.insert(
            (old.clone(), hash.clone()),
            ReadyDelta {
                target: target.len(),
                source: bytes.len(),
                packed: ready,
            },
        );
    }
    Ok(Some(PreparedFile {
        stat,
        hash: Some(hash),
        packed,
    }))
}
