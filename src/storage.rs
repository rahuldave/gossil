//! Local storage uses one connection for each repository file. An open for writing
//! sets and verifies WAL, and an open for reading admits WAL or the rollback journal
//! as it finds it. Every open verifies foreign keys, FULL and a busy
//! timeout of 15,000 ms. A write begins with `BEGIN IMMEDIATE`, and a read with
//! `BEGIN DEFERRED` under `PRAGMA query_only`, so in WAL mode a read waits for no
//! writer. A store opened for reading holds one snapshot for its whole life.
//!
//! Unexpected owner destruction poisons the store and closes its connection.
//! Local SQL blocks its current poll; cancellation after COMMIT cannot undo it.
//!
//! The core-only native provider has a reviewed date backport. Its source identity
//! is recorded in `evidence/libsql-provider/provenance.json`. Native repository
//! creation and admission parse the empty root on this same connection. General
//! artifact crosslinks, runtime clocks and broader date compatibility remain unqualified.
//!
//! Catalog 15 supports native initialization, any number of checkout registrations and exact private recorded history.
//! Bound catalog1 retains private writes.
//! A marker of an older Gossil catalog (2, or 4 to 14) is refused before any effect, without migration.
//!
//! ## Recommendations
//! Use one owner for a complete mutation and explicitly commit or roll back.
//! Use LocalOwnerRepository for admitted native content and explicit finite limits.
mod backup;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the local record readers that use the codec are not built yet"
    )
)]
mod command_codec;
mod content;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the local record readers that meter queries are not built yet"
    )
)]
mod metered_query;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the file operations that use these limits are not built yet"
    )
)]
mod operation_limits;
mod policy;
mod repository;
mod schema;
pub use backup::{BackupSummary, RestoreSummary};
pub(crate) use backup::{backup, restore};
pub use content::Limits;
pub use repository::check_branch_tasks_name;
pub use repository::check_capture_name;
pub use repository::{
    AddOptions, AddOutcome, AdmissionLimits, AtRef, BoundWorkingCopy, BranchEntry, BranchInfo,
    BranchListRequest, BranchMarkOutcome, BranchMarkRequest, BranchNewOutcome, BranchNewRequest,
    BranchState, BranchTasks, CHECKOUT_LOCATION, CHECKOUT_ROOT, CaptureOutcome, CaptureRequest,
    CatRequest, ChangeBind, ChangeBound, ChangeDescribe, ChangeEntry, ChangeFinish, ChangeFinished,
    ChangeLink, ChangeNew, ChangeQuery, ChangeSource, ChangeStart, ChangeStarted, CheckoutStatus,
    CheckoutView, ClaimedPath, ClockDate, CloseRequest, CommitChange, CommitOptions,
    CommittedPoint, CompartmentCheckIn, CompartmentEntry, CompartmentStatus, CreateOptions,
    DefaultLocation, DiffRequest, FileAction, FileChange, ForkOutcome, ForkRequest, FossilLock,
    HeldPath, InitializeOptions, IssueLimits, IssueMatch, IssueRecord, IssueTicket, LandOutcome,
    LandRequest, LinkCheckin, LinkRefusal, LinkSource, LinkTarget, LinksReport, LinksRequest,
    LocalOwnerRepository, MaterializeKind, NamedChange, OtherLeaf, PathKind, PathsChange,
    PathsEdit, PathsEdited, PendingAdd, PointAt, PointEntry, PointMember, PointUnlink,
    PointWritten, PointsAt, Privacy, PrivateIssueRequest, PrivateRecordWrite,
    PrivateRecordingOutcome, PrivateRecordingRequest, ProjectInitRequest, PublishedArtifact,
    PurgeOutcome, PurgePlan, PurgeRequest, PurgeScope, PurgedEntry, RecordReference,
    RecordedCheckin, ResolvedLink, RevertAction, RevertLine, RevertOutcome, RevertRequest,
    SharedView, SkippedEntry, SkippedPath, SourceEntry, SourceForgotten, SourceLocate,
    SourceLocated, SourceLocation, SourcePublished, TagEntry, TagOutcome, TagRequest, TakenIn,
    TrackedChange, TrackedState, TrackingLimits, UndoAction, UndoDirection, UndoLine, UndoNote,
    UndoOutcome, UndoRequest, UpdateOutcome, UpdateRequest, UserSource, VerifySummary,
    VersionStamp,
};
pub use repository::{CaptureEntry, CaptureExportOutcome, CaptureExportRequest, capture_shown};
pub(crate) use repository::{EVENT_ROW_BYTES, FIXED_COMPARTMENT_NAMES, UNMETERED, to_hex};
#[cfg(test)]
pub(crate) use repository::{IssuePhase, inject_issue_failure, inject_row_ceiling};
pub use repository::{
    RestoreCheck, UnclaimedFile, UnclaimedKind, WorkingCopyCheck, WorkingCopyFiles, guard_cause,
};
pub(crate) use repository::{claim_next_words, claim_owner_words};
mod lifecycle;
mod lock_holder;
use lifecycle::FileIdentity;

use libsql::{Builder, Connection, Value};
use std::{fmt, path::Path, sync::Arc, time::Duration};

/// A connection waits this many milliseconds, 15,000, for the write lock of
/// another process.
///
/// Fossil sets the same value. But a `fossil commit` behind a held lock still
/// fails at once, so only Gossil waits.
///
/// A command that still finds the lock held then fails with `database is locked`,
/// and [`crate::vcs_open::retry_locked`] runs it once more. A read takes no write
/// lock. In WAL mode it waits only while SQLite recovers or closes the log, and
/// within this same timeout.
pub(crate) const BUSY_TIMEOUT_MS: u64 = 15_000;

/// An operation failure, with a separate checked-cleanup failure when present.
#[derive(Debug, Clone)]
pub struct StorageError {
    /// First operation or state failure.
    pub operation: String,
    /// Rollback failure; absence does not establish power-loss durability.
    pub cleanup: Option<String>,
    /// Original input or engine failure retained for error-chain inspection.
    source: Option<Arc<dyn std::error::Error + Send + Sync>>,
}
impl fmt::Display for StorageError {
    /// Format the operation failure and any separate cleanup failure.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.operation)?;
        if let Some(cleanup) = &self.cleanup {
            write!(f, "; cleanup: {cleanup}")?;
        }
        Ok(())
    }
}
impl std::error::Error for StorageError {
    /// Expose the original input or engine error when one is available.
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source.as_deref().map(|error| error as _)
    }
}
impl From<libsql::Error> for StorageError {
    /// Preserve the original engine error and its diagnostic.
    fn from(error: libsql::Error) -> Self {
        Self {
            operation: error.to_string(),
            cleanup: None,
            source: Some(Arc::new(error)),
        }
    }
}
impl StorageError {
    /// Preserve a non-SQL failure as the original operation cause.
    /// # Arguments
    /// * `message` - Context describing the failed operation.
    /// * `error` - Underlying error to retain.
    /// # Returns
    /// A storage error retaining the original cause.
    fn caused(
        message: impl Into<String>,
        error: impl std::error::Error + Send + Sync + 'static,
    ) -> Self {
        Self {
            operation: message.into(),
            cleanup: None,
            source: Some(Arc::new(error)),
        }
    }
    /// Construct a state error without a cleanup failure.
    /// # Arguments
    /// * `message` - Explanation of the failed ownership or configuration check.
    /// # Returns
    /// An error without an engine source.
    fn state(message: impl Into<String>) -> Self {
        Self {
            operation: message.into(),
            cleanup: None,
            source: None,
        }
    }
    /// Refuse a repository whose marker names an older Gossil catalog (CAT-07).
    /// # Arguments
    /// * `found` - The older catalog that the one stored marker names.
    /// # Returns
    /// An error whose source is [`OlderCatalog`], so that the CLI can exit 78.
    fn older_catalog(found: i64) -> Self {
        let older = OlderCatalog { found };
        Self {
            operation: older.to_string(),
            cleanup: None,
            source: Some(Arc::new(older)),
        }
    }
    /// Refuse a row that is larger than one SQLite row holds.
    /// # Arguments
    /// * `large` - The table, the size of the row and the ceiling.
    /// # Returns
    /// An error whose source is [`RowTooLarge`], so that the CLI can exit 64.
    fn row_too_large(large: RowTooLarge) -> Self {
        Self {
            operation: large.to_string(),
            cleanup: None,
            source: Some(Arc::new(large)),
        }
    }
    /// Refuse a request that this build does not support, such as a version that holds
    /// a symlink.
    /// # Arguments
    /// * `message` - What is unsupported, and why.
    /// # Returns
    /// An error whose source is [`Unsupported`], so that the CLI can exit 69.
    pub(crate) fn unsupported(message: impl Into<String>) -> Self {
        let message = message.into();
        Self {
            operation: message.clone(),
            cleanup: None,
            source: Some(Arc::new(Unsupported(message))),
        }
    }
    /// Refuse a request whose form a command does not take, such as `gos v links --private`
    /// with a working file of a compartment.
    /// # Arguments
    /// * `message` - What is refused, and why.
    /// # Returns
    /// An error whose source is [`UsageRefused`], so that the CLI can exit 64.
    pub(crate) fn usage(message: impl Into<String>) -> Self {
        let message = message.into();
        Self {
            operation: message.clone(),
            cleanup: None,
            source: Some(Arc::new(UsageRefused(message))),
        }
    }
    /// Refuse a write whose working copy cannot be used as it stands, such as a write of a
    /// check-in C over a Git worktree whose `HEAD` names no commit (CBR-09).
    /// # Arguments
    /// * `message` - What is refused, and what to do.
    /// # Returns
    /// An error whose source is [`Unusable`], so that the CLI can exit 78.
    pub(crate) fn unusable(message: impl Into<String>) -> Self {
        let message = message.into();
        Self {
            operation: message.clone(),
            cleanup: None,
            source: Some(Arc::new(Unusable(message))),
        }
    }
    /// Refuse a repository that has lost its Gossil tables, as after a stock `fossil rebuild`.
    /// # Returns
    /// An error whose source is [`LostTables`], so that the CLI can exit 78.
    fn lost_tables() -> Self {
        Self {
            operation: LostTables.to_string(),
            cleanup: None,
            source: Some(Arc::new(LostTables)),
        }
    }
    /// Name the repository in an older-catalog refusal, with the full CAT-07 message.
    /// # Arguments
    /// * `repository` - The repository path that the caller selected.
    /// # Returns
    /// The same error. An older-catalog refusal gets the three lines of CAT-07.
    fn naming_repository(mut self, repository: &Path) -> Self {
        if let Some(older) = self.older() {
            self.operation = format!(
                "gossil: repository {} is at {}.\n\
                 Gossil has no upgrade path before its first real release.\n\
                 Create a new repository with gos v init.",
                repository.display(),
                older.catalogs(),
            );
        }
        self
    }
    /// Return the older-catalog refusal that this error carries, if any.
    /// # Returns
    /// The refusal of CAT-07, when the stored marker named an older Gossil catalog.
    fn older(&self) -> Option<OlderCatalog> {
        self.source
            .as_deref()
            .and_then(|source| source.downcast_ref::<OlderCatalog>())
            .copied()
    }
}

/// Reports a repository at a Gossil catalog older than the newest catalog of this build.
///
/// Gossil has no upgrade path before its first real release (CAT-05), so every
/// command refuses such a repository before any effect, and the CLI exits 78.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OlderCatalog {
    /// The catalog that the one stored marker names.
    pub(crate) found: i64,
}
impl OlderCatalog {
    /// Name the catalog found and the catalog that this build needs.
    /// # Returns
    /// The text `catalog N, and this build needs catalog M`.
    fn catalogs(self) -> String {
        format!(
            "catalog {}, and this build needs catalog {}",
            self.found,
            schema::NEWEST_CATALOG
        )
    }
}
impl fmt::Display for OlderCatalog {
    /// Name the catalog found and the catalog that this build needs.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "repository is at {}", self.catalogs())
    }
}
impl std::error::Error for OlderCatalog {}

/// Reports a repository that holds Fossil tables but not the Gossil tables.
///
/// A stock `fossil rebuild` drops every table that Fossil does not know, so it drops
/// each `g_` table. Nothing in the file can restore them, so every command refuses
/// the repository, and the CLI exits 78.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LostTables;
impl fmt::Display for LostTables {
    /// Say what happened and what to do.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(
            "this repository has lost its Gossil tables (was `fossil rebuild` run on it?); restore a backup with gos v backup --repository REPO --restore BACKUP",
        )
    }
}
impl std::error::Error for LostTables {}

/// Reports a working copy that a write cannot use as it stands, such as a Git worktree
/// whose `HEAD` names no commit, so that the CLI exits 78.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unusable(pub(crate) String);
impl fmt::Display for Unusable {
    /// Give the message.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Unusable {}

/// Reports a row of values that one SQLite row cannot hold.
///
/// SQLite holds a row of at most 1,000,000,000 bytes, its default `SQLITE_MAX_LENGTH`.
/// The provider stores a longer single value as NULL with no error, so a writer
/// refuses such a row before its first write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RowTooLarge {
    /// The table of the row.
    pub(crate) table: &'static str,
    /// The bytes of the values of the row.
    pub(crate) bytes: usize,
    /// The most bytes that the values of one row may hold.
    pub(crate) ceiling: usize,
}
impl fmt::Display for RowTooLarge {
    /// Name the table, the size and the ceiling.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the {} row of {} bytes is more than the {} bytes of one row",
            self.table, self.bytes, self.ceiling
        )
    }
}
impl std::error::Error for RowTooLarge {}

/// Say whether a failure is a row that one SQLite row cannot hold.
/// # Arguments
/// * `error` - The failure.
/// # Returns
/// True when the error chain holds a [`RowTooLarge`] refusal.
pub(crate) fn row_too_large(error: &(dyn std::error::Error + 'static)) -> bool {
    std::iter::successors(Some(error), |current| current.source()).any(|e| e.is::<RowTooLarge>())
}

/// Reports a request that this build does not support, such as a version that holds a
/// symlink, so that the CLI exits 69.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unsupported(pub(crate) String);
impl fmt::Display for Unsupported {
    /// Say what is unsupported.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Unsupported {}

/// Say whether a failure is a request that this build does not support.
/// # Arguments
/// * `error` - The failure.
/// # Returns
/// True when the error chain holds an [`Unsupported`] refusal. The CLI then exits 69.
pub(crate) fn unsupported(error: &(dyn std::error::Error + 'static)) -> bool {
    std::iter::successors(Some(error), |current| current.source()).any(|e| e.is::<Unsupported>())
}

/// Reports a request whose form the command does not take, so that the CLI exits 64.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UsageRefused(pub(crate) String);
impl fmt::Display for UsageRefused {
    /// Say what is refused.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for UsageRefused {}

/// Say whether a failure is a request whose form the command does not take.
/// # Arguments
/// * `error` - The failure.
/// # Returns
/// True when the error chain holds a [`UsageRefused`] refusal. The CLI then exits 64.
pub(crate) fn usage_refused(error: &(dyn std::error::Error + 'static)) -> bool {
    std::iter::successors(Some(error), |current| current.source()).any(|e| e.is::<UsageRefused>())
}

/// Give the way out of a date refusal: a later date, or the clock.
/// # Arguments
/// * `newest` - The newest date that the new one must follow, as text.
/// # Returns
/// The words that end the refusal.
pub(crate) fn later_date(newest: &str) -> String {
    format!(
        "give --date-override with a date after {newest}, or leave it out to use the clock; a date more than one day after the clock also needs --allow-future"
    )
}

/// Say whether a failure names a repository that no command of this build can use.
/// # Arguments
/// * `error` - The failure.
/// # Returns
/// True when the error chain holds an [`OlderCatalog`], [`LostTables`] or [`Unusable`]
/// refusal. The CLI then exits 78.
pub(crate) fn unusable(error: &(dyn std::error::Error + 'static)) -> bool {
    std::iter::successors(Some(error), |current| current.source())
        .any(|e| e.is::<OlderCatalog>() || e.is::<LostTables>() || e.is::<Unusable>())
}

/// A checked commit failure retains separate operation and cleanup causes.
/// A cleanup failure means the uncertain connection was discarded and its store poisoned.
#[derive(Debug)]
pub struct CommitFailure {
    /// The original failure comes from a latched operation, COMMIT or idle restoration.
    pub operation: StorageError,
    /// A cleanup failure comes from an independent rollback or idle-restoration error.
    pub cleanup: Option<StorageError>,
}

/// Open the selected native provider while preserving non-UTF-8 Unix filename bytes.
/// SQLite URI percent encoding bridges the Rust driver's UTF-8 filename boundary.
/// It does not change repository bytes or introduce another storage engine.
/// # Arguments
/// * `path` - Native filesystem name, rejected if it contains NUL.
/// * `flags` - Existing native read/write/create flags.
/// # Returns
/// The configured database factory for that exact filename.
/// # Errors
/// Returns filename, current-directory or original libsql open failures.
pub(crate) async fn open_native_database(
    path: &Path,
    flags: libsql::OpenFlags,
) -> Result<libsql::Database, StorageError> {
    std::ffi::CString::new(path.as_os_str().as_encoded_bytes())
        .map_err(|e| StorageError::caused("invalid local database path", e))?;
    if path.as_os_str().is_empty() {
        return Ok(Builder::new_local(path).flags(flags).build().await?);
    }
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| StorageError::caused("local database current directory unavailable", e))?
            .join(path)
    };
    // Native command paths are filesystem names. An absolute filename cannot
    // accidentally activate SQLite's compiled-in `file:` URI interpretation.
    if absolute.to_str().is_some() {
        return Ok(Builder::new_local(&absolute).flags(flags).build().await?);
    }
    // An explicit empty authority preserves even a native leading double slash.
    let mut uri = String::from("file://");
    for byte in absolute.as_os_str().as_encoded_bytes() {
        use std::fmt::Write;
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(byte) {
            uri.push(*byte as char);
        } else {
            write!(&mut uri, "%{byte:02X}").unwrap();
        }
    }
    // SQLITE_OPEN_URI, from the pinned provider's sqlite3.h. Preserve all selected flags.
    let flags = libsql::OpenFlags::from_bits_retain(flags.bits() | 0x00000040);
    Ok(Builder::new_local(uri).flags(flags).build().await?)
}

/// Says how SQLite opens a repository file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileMode {
    /// The usual open, of a file that the process may write.
    ReadWrite,
    /// The process may only read the file. SQLite opens it read-only, and keeps its
    /// locks and its WAL index, so a writer of another process stays safe.
    ReadOnly,
    /// The mode of the file has no write bit, so no process writes it, and its WAL holds
    /// no frame. SQLite opens it with `immutable=1`, without locks or a WAL index. A
    /// read-only mount alone does not give this mode, because another mount may write
    /// the file.
    Immutable,
}

/// Open a repository file in a [`FileMode`].
/// # Arguments
/// * `path` - The file.
/// * `mode` - How SQLite opens it.
/// * `flags` - The flags of [`FileMode::ReadWrite`].
/// # Returns
/// The database.
/// # Errors
/// Gives the failures of [`open_native_database`].
pub(crate) async fn open_file_database(
    path: &Path,
    mode: FileMode,
    flags: libsql::OpenFlags,
) -> Result<libsql::Database, StorageError> {
    match mode {
        FileMode::ReadWrite => open_native_database(path, flags).await,
        FileMode::ReadOnly => {
            open_native_database(path, libsql::OpenFlags::SQLITE_OPEN_READ_ONLY).await
        }
        FileMode::Immutable => {
            let uri = immutable_uri(path);
            // SQLITE_OPEN_URI, as in open_native_database.
            let flags = libsql::OpenFlags::from_bits_retain(
                libsql::OpenFlags::SQLITE_OPEN_READ_ONLY.bits() | 0x00000040,
            );
            Ok(Builder::new_local(uri).flags(flags).build().await?)
        }
    }
}

/// Give the URI that opens a file with `immutable=1`.
/// # Arguments
/// * `path` - The resolved, absolute path of the file.
/// # Returns
/// The URI, with each byte that a URI path may not hold written as `%XX`, a NUL byte
/// included.
pub(crate) fn immutable_uri(path: &Path) -> String {
    let mut uri = String::from("file://");
    for byte in path.as_os_str().as_encoded_bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(byte) {
            uri.push(*byte as char);
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri.push_str("?immutable=1");
    uri
}

/// Says whether a store may write, or holds one read snapshot for its whole life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Access {
    /// The store sets WAL, and each transaction is a read or the one writer.
    Write,
    /// The store changes no journal mode, and its open begins one deferred read
    /// transaction that lasts until the store is dropped. Every read of the store sees
    /// that one snapshot, and every write is refused.
    Read,
}

/// Says how a transaction began, and so how it ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// `BEGIN IMMEDIATE`, the one writer of the database. `COMMIT` ends it.
    Write,
    /// `BEGIN DEFERRED` under `PRAGMA query_only`. `ROLLBACK` ends it, and the end
    /// clears `query_only`.
    Read,
    /// A read inside the snapshot of an [`Access::Read`] store. It begins and ends no
    /// transaction of SQLite, and the snapshot stays open after it.
    Nested,
}

/// A configured local database with exactly one unexposed connection.
pub struct LocalStore {
    /// Sole connection, absent while a mutation owns it or after poisoning.
    connection: Option<Connection>,
    /// Whether an abnormal exit prevents reuse.
    poisoned: bool,
    /// Cooperative pathname expectation for repository constructors.
    identity: Option<FileIdentity>,
    /// Whether the connection holds the read snapshot of an [`Access::Read`] store.
    snapshot: bool,
}
impl Drop for LocalStore {
    /// Observe before releasing the safe provider; this does not certify engine disposal.
    fn drop(&mut self) {
        if let Some(identity) = &self.identity {
            let _ = identity.observe();
        }
        drop(self.connection.take());
    }
}
impl LocalStore {
    /// Open and verify a local file database; never fall back to memory.
    /// Nonempty paths are literal native filenames, including `file:` and URI punctuation.
    /// Raw Unix filename bytes remain subject to the filesystem's acceptance rules.
    /// # Arguments
    /// * `path` - Local database file, whose parent must exist.
    /// # Returns
    /// A store with one verified idle connection.
    /// # Errors
    /// Returns an error for invalid input, open, configuration or verification failure.
    /// An embedded NUL returns an error with a [`std::ffi::NulError`] source.
    /// Driver failures retain their original [`libsql::Error`] source.
    /// # Examples
    /// ```no_run
    /// # async fn lifecycle(path: &std::path::Path) -> Result<(), gossil::storage::StorageError> {
    /// use gossil::storage::LocalStore;
    /// let mut store = LocalStore::open(path).await?;
    /// assert!(!store.is_poisoned());
    /// store.begin_write().await?.commit().await?;
    /// store.begin_write().await?.rollback().await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn open(path: impl AsRef<Path>) -> Result<Self, StorageError> {
        Self::open_inner(path, true).await
    }
    /// Construct and verify one retained connection.
    /// # Arguments
    /// * `path` - Database path, or the private in-memory fixture name.
    /// * `file` - Require WAL for files; fixtures instead verify memory mode.
    /// # Returns
    /// A configured store or the opening or verification error.
    /// # Errors
    /// Returns an input error for an embedded NUL, engine errors for opening or
    /// configuration failures, or a state error when required settings differ.
    async fn open_inner(path: impl AsRef<Path>, file: bool) -> Result<Self, StorageError> {
        Self::open_observed(path.as_ref(), file, None, Access::Write).await
    }
    /// Open with cooperative regular-file observations before and after engine entry.
    ///
    /// A write store sets WAL. A read store changes no journal mode: it accepts WAL,
    /// and the rollback journal of a file whose mode another tool changed. It then
    /// begins its one snapshot, under `PRAGMA query_only`, so no statement of the store
    /// can write.
    /// # Arguments
    /// * `path` - Literal database filename.
    /// * `file` - Require file WAL configuration.
    /// * `identity` - Previously captured regular-file identity.
    /// * `access` - Whether the store may write, or reads one snapshot.
    /// # Returns
    /// A configured store retaining the optional identity. A read store holds its
    /// snapshot.
    /// # Errors
    /// Retains pathname, configuration and engine failures. A snapshot that cannot
    /// begin within the busy timeout gives `database is locked`.
    async fn open_observed(
        path: &Path,
        file: bool,
        identity: Option<FileIdentity>,
        access: Access,
    ) -> Result<Self, StorageError> {
        Self::open_observed_mode(path, file, identity, access, FileMode::ReadWrite).await
    }
    /// Open a store as [`Self::open_observed`] does, with a file that the process may
    /// only read.
    /// # Arguments
    /// * `path` - Database path.
    /// * `file` - Whether the path names a file, and not memory.
    /// * `identity` - The identity that the file must keep.
    /// * `access` - Whether the store writes or reads one snapshot. A file that the
    ///   process may only read takes [`Access::Read`].
    /// * `mode` - How SQLite opens the file.
    /// # Returns
    /// A store with one verified idle connection.
    /// # Errors
    /// As for [`Self::open_observed`].
    async fn open_observed_mode(
        path: &Path,
        file: bool,
        identity: Option<FileIdentity>,
        access: Access,
        mode: FileMode,
    ) -> Result<Self, StorageError> {
        if let Some(expected) = &identity {
            expected.observe()?;
        }
        let database = if file {
            open_file_database(path, mode, libsql::OpenFlags::default()).await?
        } else {
            // The pinned driver unwraps CString construction at connect.
            std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).map_err(|error| {
                StorageError {
                    operation: format!("invalid local database path: {error}"),
                    cleanup: None,
                    source: Some(Arc::new(error)),
                }
            })?;
            Builder::new_local(path).build().await?
        };
        let connection = database.connect()?;
        connection.busy_timeout(Duration::from_millis(BUSY_TIMEOUT_MS))?;
        connection.execute("PRAGMA foreign_keys=ON", ()).await?;
        connection.execute("PRAGMA synchronous=FULL", ()).await?;
        let read = access == Access::Read;
        if file && !read {
            materialize(&connection, "PRAGMA journal_mode=WAL").await?;
        }
        let modes: &[&str] = match (file, read) {
            (false, _) => &["memory"],
            (true, false) => &["wal"],
            (true, true) => &["wal", "delete"],
        };
        let journal = materialize(&connection, "PRAGMA journal_mode").await?;
        if !modes
            .iter()
            .any(|mode| journal == vec![vec![Value::Text((*mode).into())]])
        {
            return Err(StorageError::state(
                "configuration disagreement: PRAGMA journal_mode",
            ));
        }
        for (sql, expected) in [
            ("PRAGMA foreign_keys", Value::Integer(1)),
            ("PRAGMA synchronous", Value::Integer(2)),
            (
                "PRAGMA busy_timeout",
                Value::Integer(BUSY_TIMEOUT_MS as i64),
            ),
        ] {
            if materialize(&connection, sql).await? != vec![vec![expected]] {
                return Err(StorageError::state(format!(
                    "configuration disagreement: {sql}"
                )));
            }
        }
        if let Some(expected) = &identity {
            expected.observe()?;
        }
        let mut store = Self {
            connection: Some(connection),
            poisoned: false,
            identity,
            snapshot: false,
        };
        if read {
            store.begin_snapshot().await?;
        }
        Ok(store)
    }
    /// Begin the one read snapshot of an [`Access::Read`] store.
    ///
    /// The store sets `PRAGMA query_only` and begins a deferred transaction. Its first
    /// read takes the snapshot of SQLite, so a commit of another process after it stays
    /// unseen until the store is dropped. In WAL mode the snapshot waits for no writer.
    /// # Returns
    /// Nothing, once the snapshot is taken.
    /// # Errors
    /// Gives the engine failure, such as `database is locked` after the busy timeout.
    /// A failure poisons the store and drops its connection.
    async fn begin_snapshot(&mut self) -> Result<(), StorageError> {
        let connection = self
            .connection
            .as_ref()
            .ok_or_else(|| StorageError::state("store poisoned"))?;
        let begun = async {
            connection.execute("PRAGMA query_only=1", ()).await?;
            connection.execute("BEGIN DEFERRED", ()).await?;
            materialize(connection, "SELECT count(*) FROM sqlite_schema").await?;
            Ok::<_, StorageError>(())
        }
        .await;
        if begun.is_err() {
            self.poisoned = true;
            drop(self.connection.take());
        }
        self.snapshot = begun.is_ok();
        begun
    }
    /// Report whether unexpected destruction or failed cleanup prevents reuse.
    /// # Returns
    /// True when reconstruction is required.
    pub fn is_poisoned(&self) -> bool {
        self.poisoned
    }
    /// Begin IMMEDIATE before returning the uniquely borrowed mutation owner.
    /// # Returns
    /// The sole write owner after SQLite acquired its write reservation.
    /// # Errors
    /// Returns an error for a poisoned store or failed BEGIN; failed BEGIN poisons it.
    /// A store that holds a read snapshot refuses every write, and stays usable.
    /// # Examples
    /// A second owner cannot borrow the store while the first owner remains active.
    /// ```compile_fail
    /// async fn overlapping(store: &mut gossil::storage::LocalStore) {
    ///     let first = store.begin_write().await.unwrap();
    ///     let second = store.begin_write().await.unwrap();
    ///     first.rollback().await.unwrap();
    /// }
    /// ```
    pub async fn begin_write(&mut self) -> Result<WriteTransaction<'_>, StorageError> {
        if self.snapshot {
            return Err(StorageError::state(READ_ONLY));
        }
        let database = self
            .identity
            .as_ref()
            .map(|identity| identity.database().to_path_buf());
        let mut owner = self.owner(Kind::Write)?;
        match owner.execute("BEGIN IMMEDIATE").await {
            Ok(()) => Ok(owner),
            Err(mut error) => {
                // A writer that gave up on the lock names the process that holds it,
                // when the kernel reports one. A process that ended holds no lock.
                if busy(&error)
                    && let Some(holder) = database.as_deref().and_then(lock_holder::describe)
                {
                    error.operation = format!("{}; {holder}", error.operation);
                }
                Err(error)
            }
        }
    }
    /// Begin a transaction that reads and never writes.
    ///
    /// Outside a snapshot, it sets `PRAGMA query_only` and issues `BEGIN DEFERRED`. In
    /// WAL mode such a read waits for no writer, and no writer waits for it. Inside
    /// the snapshot of an [`Access::Read`] store, it begins nothing and reads that
    /// snapshot. Either way SQLite refuses each write of the owner.
    /// # Returns
    /// The sole owner of the connection, for reads only.
    /// # Errors
    /// Returns an error for a poisoned store or a failed BEGIN; a failed BEGIN poisons it.
    pub(crate) async fn begin_read(&mut self) -> Result<WriteTransaction<'_>, StorageError> {
        let kind = if self.snapshot {
            Kind::Nested
        } else {
            Kind::Read
        };
        let mut owner = self.owner(kind)?;
        if kind == Kind::Read {
            owner.execute("PRAGMA query_only=1").await?;
            owner.execute("BEGIN DEFERRED").await?;
        }
        Ok(owner)
    }
    /// Rewrite every page of the SQLite file with `VACUUM`, outside any transaction.
    ///
    /// `gos v purge` runs it after its write, so no free page keeps an old version of
    /// a removed artifact. `VACUUM` keeps each `INTEGER PRIMARY KEY`, such as the RID of
    /// `blob`.
    ///
    /// The `VACUUM` waits for the busy timeout of 15,000 ms when `wait` is true, and not
    /// at all otherwise, as [`LocalStore::checkpoint`] does.
    /// # Arguments
    /// * `wait` - Wait for the busy timeout, or give up at once.
    /// # Returns
    /// True after the `VACUUM`, false when a lock of another process blocked it and
    /// `wait` is false.
    /// # Errors
    /// Refuses a poisoned store, a store that holds a read snapshot, and engine
    /// failures, such as a full disk.
    pub(crate) async fn vacuum(&mut self, wait: bool) -> Result<bool, StorageError> {
        if self.snapshot {
            return Err(StorageError::state(READ_ONLY));
        }
        let connection = self
            .connection
            .as_ref()
            .ok_or_else(|| StorageError::state("store poisoned"))?;
        if !wait {
            connection.busy_timeout(Duration::ZERO)?;
        }
        let result = connection.execute("VACUUM", ()).await;
        if !wait {
            connection.busy_timeout(Duration::from_millis(BUSY_TIMEOUT_MS))?;
        }
        let result = result.map_err(StorageError::from);
        if let Err(error) = &result
            && !wait
            && busy(error)
        {
            return Ok(false);
        }
        result?;
        Ok(true)
    }

    /// Copy the WAL into the SQLite file and empty it, with
    /// `PRAGMA wal_checkpoint(TRUNCATE)`.
    ///
    /// The checkpoint waits for the busy timeout of 15,000 ms when `wait` is true, and
    /// not at all otherwise. A reader of another process that still reads the WAL
    /// blocks it.
    /// # Arguments
    /// * `wait` - Wait for the busy timeout, or give up at once.
    /// # Returns
    /// True when the WAL is empty, false when a reader or a writer blocked it.
    /// # Errors
    /// Refuses a poisoned store, a store that holds a read snapshot, and engine
    /// failures.
    pub(crate) async fn checkpoint(&mut self, wait: bool) -> Result<bool, StorageError> {
        if self.snapshot {
            return Err(StorageError::state(READ_ONLY));
        }
        let connection = self
            .connection
            .as_ref()
            .ok_or_else(|| StorageError::state("store poisoned"))?;
        if !wait {
            connection.busy_timeout(Duration::ZERO)?;
        }
        let rows = materialize(connection, "PRAGMA wal_checkpoint(TRUNCATE)").await;
        if !wait {
            connection.busy_timeout(Duration::from_millis(BUSY_TIMEOUT_MS))?;
        }
        checkpoint_done(&rows?)
    }

    /// Lend the sole connection to a new transaction owner.
    /// # Arguments
    /// * `kind` - How the transaction begins and ends.
    /// # Returns
    /// The owner, which begins no SQL transaction itself.
    /// # Errors
    /// Refuses a poisoned store.
    fn owner(&mut self, kind: Kind) -> Result<WriteTransaction<'_>, StorageError> {
        let connection = self
            .connection
            .take()
            .ok_or_else(|| StorageError::state("store poisoned"))?;
        Ok(WriteTransaction {
            store: self,
            connection: Some(connection),
            failure: None,
            kind,
            lenient: false,
            #[cfg(test)]
            fail_control: None,
        })
    }
}

/// Say whether a failure is `SQLITE_BUSY`, the refusal of a lock that another
/// connection holds past the busy timeout.
/// # Arguments
/// * `error` - The failure.
/// # Returns
/// True when the engine failure in the chain has the primary result code 5.
fn busy(error: &StorageError) -> bool {
    std::iter::successors(Some(error as &(dyn std::error::Error + 'static)), |error| {
        error.source()
    })
    .any(|error| {
        matches!(
            error.downcast_ref::<libsql::Error>(),
            Some(libsql::Error::SqliteFailure(code, _)) if code & 0xff == 5
        )
    })
}

/// Read the result of `PRAGMA wal_checkpoint(TRUNCATE)`.
///
/// The one row holds the flag of a blocked checkpoint, the frames of the WAL and the
/// frames that the checkpoint copied. A truncated WAL holds no frame.
/// # Arguments
/// * `rows` - The rows of the pragma.
/// # Returns
/// True when the checkpoint was not blocked and the WAL holds no frame.
/// # Errors
/// Refuses a result of another shape.
fn checkpoint_done(rows: &[Vec<Value>]) -> Result<bool, StorageError> {
    match rows {
        [row] => match row.as_slice() {
            [Value::Integer(busy), Value::Integer(log), _] => Ok(*busy == 0 && *log <= 0),
            _ => Err(StorageError::state("wal_checkpoint result invalid")),
        },
        _ => Err(StorageError::state("wal_checkpoint result invalid")),
    }
}

/// The refusal of a write through a store that holds a read snapshot.
pub(crate) const READ_ONLY: &str = "a read command cannot write to the repository";
/// Own an exclusive write boundary without exposing a connection, statement or lazy result.
///
/// # Examples
/// The raw connection and arbitrary SQL helpers are private to this module.
/// ```compile_fail
/// fn raw_alias(owner: &gossil::storage::WriteTransaction<'_>) {
///     let alias = owner.connection();
/// }
/// ```
/// ```compile_fail
/// async fn arbitrary_sql(owner: &mut gossil::storage::WriteTransaction<'_>) {
///     owner.execute("DELETE FROM tasks").await.unwrap();
/// }
/// ```
pub struct WriteTransaction<'a> {
    /// Exclusively borrowed destination for a confirmed idle connection.
    store: &'a mut LocalStore,
    /// Sole connection until explicit checked termination.
    connection: Option<Connection>,
    /// First failure, retained even when an internal caller catches its result.
    failure: Option<StorageError>,
    /// How the transaction began, and so how it ends.
    kind: Kind,
    /// True while a read that is not the full proof walks the history. Such a read shows
    /// a check-in of stock Fossil with a card that Gossil does not replay, such as an N
    /// card or the renames of a merge. It also leaves out a public leaf of stock Fossil
    /// on a `gossil-private/` name. The read refuses neither, and a write and `verify`
    /// refuse both.
    pub(crate) lenient: bool,
    #[cfg(test)]
    /// Narrow control-result failure seam; it does not simulate disk failure.
    fail_control: Option<&'static str>,
}
impl WriteTransaction<'_> {
    /// Tell a transaction that may write from a read.
    /// # Returns
    /// True for a transaction of `BEGIN IMMEDIATE`, false for a read snapshot.
    pub(crate) fn writes(&self) -> bool {
        self.kind == Kind::Write
    }

    /// Read the sole connection without exposing it outside this module.
    /// # Returns
    /// The armed owner's connection; terminal methods never call this after restoration.
    /// # Panics
    /// Panics if an internal caller uses the owner after its connection was restored.
    fn connection(&self) -> &Connection {
        self.connection.as_ref().expect("armed owner")
    }
    /// Latch the first operation failure before returning it.
    /// # Arguments
    /// * `result` - Completed execution, stepping or decoding result.
    /// # Returns
    /// The unchanged result after retaining its first error.
    /// # Errors
    /// Returns the supplied error unchanged.
    fn record<T>(&mut self, result: Result<T, StorageError>) -> Result<T, StorageError> {
        if let Err(error) = &result {
            self.failure.get_or_insert_with(|| error.clone());
        }
        result
    }
    /// Verify a full native content name before any storage statement.
    /// # Arguments
    /// * `name` - Full native content hash to verify.
    /// * `bytes` - Input bytes for this operation.
    /// # Returns
    /// Success when the bytes match their full native name.
    /// # Errors
    /// Rejects unsupported names, hash mismatch or a prior latched failure.
    fn verify_content_name(&mut self, name: &str, bytes: &[u8]) -> Result<(), StorageError> {
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        let result = (|| {
            let digest = match name.len() {
                40 => crate::content_hash::hex(&crate::content_hash::sha1(bytes)),
                64 => crate::content_hash::hex(&crate::content_hash::sha3(bytes, 256).unwrap()),
                _ => return Err(StorageError::state("unsupported native content name")),
            };
            if name != digest {
                return Err(StorageError::state("native content hash mismatch"));
            }
            Ok(())
        })();
        self.record(result)
    }
    /// Execute one internal statement; a caught failure still prevents further SQL.
    /// # Arguments
    /// * `sql` - Fixed internal SQL or private fixture SQL; no caller-supplied transaction control.
    /// # Returns
    /// Success after execution, or the latched failure.
    /// # Errors
    /// Returns the first latched error or the current engine execution error.
    async fn execute(&mut self, sql: &str) -> Result<(), StorageError> {
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        let result = self
            .connection()
            .execute(sql, ())
            .await
            .map(|_| ())
            .map_err(Into::into);
        self.record(result)
    }
    /// Execute fixed domain SQL with owned bound parameters and latch every failure.
    /// # Arguments
    /// * `sql` - Fixed internal parameterized SQL statement.
    /// * `values` - Owned SQL values bound to that statement.
    /// # Returns
    /// Success after the fixed statement completes.
    /// # Errors
    /// Returns the prior latched failure or the current SQL execution error.
    async fn execute_bound(
        &mut self,
        sql: &'static str,
        values: Vec<Value>,
    ) -> Result<u64, StorageError> {
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        let result = self
            .connection()
            .execute(sql, values)
            .await
            .map_err(Into::into);
        self.record(result)
    }
    /// Execute one fixed statement once for each list of bound values, through one
    /// prepared statement, and latch every failure.
    ///
    /// It prepares the statement once, so many rows cost one parse, as Fossil's own
    /// prepared statements do.
    /// # Arguments
    /// * `sql` - Fixed internal parameterized SQL statement.
    /// * `rows` - The values of each execution, in order.
    /// # Returns
    /// The count of changed rows of each execution, in order.
    /// # Errors
    /// Returns the prior latched failure or the first SQL preparation or execution
    /// error; the executions before it have run.
    async fn execute_each(
        &mut self,
        sql: &'static str,
        rows: Vec<Vec<Value>>,
    ) -> Result<Vec<u64>, StorageError> {
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        let result = async {
            let statement = self.connection().prepare(sql).await?;
            let mut counts = Vec::with_capacity(rows.len());
            for values in rows {
                let count = statement.execute(values).await;
                statement.reset();
                counts.push(count? as u64);
            }
            Ok(counts)
        }
        .await;
        self.record(result)
    }
    /// Step a private parameterized query completely before releasing owned values.
    /// # Arguments
    /// * `sql` - Internal SQL, either fixed or assembled from private schema names.
    /// * `values` - Owned SQL values bound to that statement.
    /// # Returns
    /// Fully materialized owned result rows.
    /// # Errors
    /// Returns the prior latched failure or SQL preparation, stepping or value-decoding errors.
    async fn query_bound(
        &mut self,
        sql: &str,
        values: Vec<Value>,
    ) -> Result<Vec<Vec<Value>>, StorageError> {
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        let result = async {
            let statement = self.connection().prepare(sql).await?;
            let mut rows = statement.query(values).await?;
            let mut output = Vec::new();
            while let Some(row) = rows.next().await? {
                let mut values = Vec::new();
                for index in 0..row.column_count() {
                    values.push(row.get_value(index)?);
                }
                output.push(values);
            }
            Ok(output)
        }
        .await;
        self.record(result)
    }
    #[cfg(test)]
    /// Fully materialize fixture queries and latch preparation, step and decode errors.
    /// # Errors
    /// Returns the first latched error or the current materialization error.
    async fn query(&mut self, sql: &str) -> Result<Vec<Vec<Value>>, StorageError> {
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        let result = materialize(self.connection(), sql).await;
        self.record(result)
    }
    /// Execute fixed control SQL, bypassing only the rollback-only latch.
    /// # Arguments
    /// * `sql` - COMMIT or ROLLBACK from a terminal method, the reset of
    ///   `query_only` after a read, or the reset of `ignore_check_constraints`
    ///   after the index integrity check.
    /// # Returns
    /// The engine or narrow fixture-control result.
    /// # Errors
    /// Returns an engine error or the private injected control failure.
    async fn control(&self, sql: &'static str) -> Result<(), StorageError> {
        #[cfg(test)]
        if self.fail_control == Some(sql) {
            return Err(StorageError::caused(
                "injected control failure",
                std::io::Error::other(format!("injected {sql} failure")),
            ));
        }
        self.connection().execute(sql, ()).await?;
        Ok(())
    }
    /// Confirm the expected state before restoring the sole connection.
    ///
    /// A write or a read must leave no transaction active. A nested read must leave
    /// the snapshot of its store active.
    /// # Returns
    /// Success after restoration, or an inconsistent-state error.
    /// # Errors
    /// Returns a state error if SQLite still reports an active transaction, or if the
    /// snapshot of a nested read ended.
    fn restore(&mut self) -> Result<(), StorageError> {
        let idle = self.connection().is_autocommit();
        if self.kind == Kind::Nested && idle {
            return Err(StorageError::state("the read snapshot ended early"));
        }
        if self.kind != Kind::Nested && !idle {
            return Err(StorageError::state("termination left transaction active"));
        }
        self.store.connection = self.connection.take();
        Ok(())
    }
    /// End the transaction as its kind requires, then restore the connection.
    ///
    /// A write commits. A read rolls back, so it can never keep a change, and then
    /// clears `query_only`. A nested read ends nothing.
    /// # Returns
    /// Success after restoration.
    /// # Errors
    /// Returns the engine error of the end, or an inconsistent-state error.
    async fn finish(&mut self) -> Result<(), StorageError> {
        match self.kind {
            Kind::Write => self.control("COMMIT").await?,
            Kind::Read => {
                self.control("ROLLBACK").await?;
                self.control("PRAGMA query_only=0").await?;
            }
            Kind::Nested => {}
        }
        self.restore()
    }
    /// Roll back when active and confirm the expected state before reuse.
    ///
    /// A nested read rolls back nothing, because the snapshot belongs to its store.
    /// # Returns
    /// Success after confirmed restoration, or a cleanup failure.
    /// # Errors
    /// Returns the rollback engine error or an inconsistent-state error.
    async fn cleanup(&mut self) -> Result<(), StorageError> {
        if self.kind != Kind::Nested && !self.connection().is_autocommit() {
            self.control("ROLLBACK").await?;
        }
        if self.kind == Kind::Read {
            self.control("PRAGMA query_only=0").await?;
        }
        self.restore()
    }
    /// Commit all changes while preserving independent operation and cleanup causes.
    /// A read owner ends its read instead. It rolls back, so it keeps no change.
    /// # Returns
    /// The commit succeeds only after COMMIT and confirmed idle restoration.
    /// # Errors
    /// Returns [`CommitFailure::operation`] for the original latched, COMMIT or
    /// idle-restoration error. [`CommitFailure::cleanup`] retains any independent
    /// rollback or idle-restoration error. An uncertain connection is discarded
    /// and the store poisoned.
    /// # Examples
    /// ```
    /// use gossil::storage::{CommitFailure, LocalStore, StorageError};
    ///
    /// async fn finish(store: &mut LocalStore) -> Result<(), StorageError> {
    ///     let transaction = store.begin_write().await?;
    ///     match transaction.commit_checked().await {
    ///         Ok(()) => Ok(()),
    ///         Err(CommitFailure { operation, cleanup }) => {
    ///             if let Some(cleanup) = cleanup {
    ///                 eprintln!("cleanup failed: {cleanup}");
    ///             }
    ///             Err(operation)
    ///         }
    ///     }
    /// }
    /// ```
    // Preserve both owned, independent failure causes in the public error contract.
    #[allow(clippy::result_large_err)]
    pub async fn commit_checked(mut self) -> Result<(), CommitFailure> {
        let outcome = if let Some(error) = self.failure.take() {
            Err(error)
        } else {
            self.finish().await
        };
        match outcome {
            Ok(()) => Ok(()),
            Err(operation) => Err(CommitFailure {
                operation,
                cleanup: self.cleanup().await.err(),
            }),
        }
    }
    /// Commit all changes, or reject a rollback-only owner with its original error.
    /// Use [`Self::commit_checked`] to retain an independently typed cleanup cause.
    /// # Returns
    /// Success only after COMMIT and confirmed idle restoration.
    /// # Errors
    /// Returns the original error with cleanup diagnostics as text. Uncertain connections
    /// are discarded. The original operation source remains available.
    pub async fn commit(self) -> Result<(), StorageError> {
        self.commit_checked().await.map_err(|failure| {
            let mut error = failure.operation;
            if let Some(cleanup) = failure.cleanup {
                error.cleanup = Some(cleanup.operation);
            }
            error
        })
    }
    /// Explicitly roll back and restore the connection only after checked cleanup.
    /// # Returns
    /// Success after rollback when no earlier operation failed.
    /// # Errors
    /// Returns the original operation error if one occurred, with any cleanup error attached.
    pub async fn rollback(mut self) -> Result<(), StorageError> {
        let original = self.failure.take();
        match (original, self.cleanup().await) {
            (None, result) => result,
            (Some(mut error), cleanup) => {
                if let Err(cleanup) = cleanup {
                    error.cleanup = Some(cleanup.operation);
                }
                Err(error)
            }
        }
    }
}
impl Drop for WriteTransaction<'_> {
    /// Poison the store and close its connection without executing SQL.
    fn drop(&mut self) {
        if let Some(connection) = self.connection.take() {
            self.store.poisoned = true;
            drop(connection);
        }
    }
}
/// Materialize owned values before returning; no statement, row or alias survives.
/// # Arguments
/// * `connection` - Sole connection borrowed within its owner.
/// * `sql` - Fixed configuration readback or fixture query.
/// # Returns
/// Owned values, or the preparation, query, stepping or decoding failure.
/// # Errors
/// Returns engine errors from preparation, query execution, stepping or value decoding.
async fn materialize(connection: &Connection, sql: &str) -> Result<Vec<Vec<Value>>, StorageError> {
    let statement = connection.prepare(sql).await?;
    let mut rows = statement.query(()).await?;
    let mut result = Vec::new();
    while let Some(row) = rows.next().await? {
        let mut values = Vec::new();
        for index in 0..row.column_count() {
            values.push(row.get_value(index)?);
        }
        result.push(values);
    }
    Ok(result)
}

#[cfg(test)]
/// Check local engine capabilities, ownership and transaction cleanup with fixture tables.
mod tests {
    use super::*;
    /// An unusable working copy gives its message, and the CLI reads it as exit 78.
    #[test]
    fn an_unusable_working_copy_names_itself() {
        let error = StorageError::unusable("HEAD names no commit");
        assert_eq!(error.operation, "HEAD names no commit");
        let source = error.source.as_ref().unwrap();
        assert_eq!(source.to_string(), "HEAD names no commit");
        assert!(unusable(&error));
    }
    /// Verify all required settings on both the first and a later file open.
    #[tokio::test]
    async fn settings_every_open() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("store.db");
        for _ in 0..2 {
            let store = LocalStore::open(&path).await.unwrap();
            let mut rows = store
                .connection
                .as_ref()
                .unwrap()
                .query("PRAGMA foreign_keys", ())
                .await
                .unwrap();
            assert_eq!(
                rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap(),
                1
            );
            let mut rows = store
                .connection
                .as_ref()
                .unwrap()
                .query("PRAGMA journal_mode", ())
                .await
                .unwrap();
            assert_eq!(
                rows.next()
                    .await
                    .unwrap()
                    .unwrap()
                    .get::<String>(0)
                    .unwrap(),
                "wal"
            );
            for (sql, expected) in [("PRAGMA synchronous", 2), ("PRAGMA busy_timeout", 15_000)] {
                assert_eq!(
                    materialize(store.connection.as_ref().unwrap(), sql)
                        .await
                        .unwrap(),
                    vec![vec![Value::Integer(expected)]]
                );
            }
        }
    }
    /// Verify BEGIN reserves the writer before any data modification.
    #[tokio::test]
    async fn immediate_before_dml() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("store.db");
        let mut first = LocalStore::open(&path).await.unwrap();
        let second = LocalStore::open(&path).await.unwrap();
        second
            .connection
            .as_ref()
            .unwrap()
            .busy_timeout(std::time::Duration::ZERO)
            .unwrap();
        let owner = first.begin_write().await.unwrap();
        assert!(
            second
                .connection
                .as_ref()
                .unwrap()
                .execute("BEGIN IMMEDIATE", ())
                .await
                .is_err()
        );
        owner.rollback().await.unwrap();
    }
    /// Verify a caught constraint error blocks later SQL and commit.
    #[tokio::test]
    async fn caught_error_rejects_commit_and_later_helper() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("store.db");
        let mut store = LocalStore::open(&path).await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        tx.execute("CREATE TABLE item(id INTEGER UNIQUE)")
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        tx.execute("INSERT INTO item VALUES(1)").await.unwrap();
        assert!(tx.execute("INSERT INTO item VALUES(1)").await.is_err());
        assert!(tx.execute("INSERT INTO item VALUES(2)").await.is_err());
        assert!(tx.commit().await.is_err());
        let mut tx = store.begin_write().await.unwrap();
        assert_eq!(
            tx.query("SELECT count(*) FROM item").await.unwrap(),
            vec![vec![Value::Integer(0)]]
        );
        tx.rollback().await.unwrap();
    }

    /// Create fixture tables through the same owner used by domain operations.
    async fn fixture(store: &mut LocalStore) {
        let mut tx = store.begin_write().await.unwrap();
        for sql in [
            "CREATE TABLE parent(id INTEGER PRIMARY KEY, name TEXT UNIQUE, bytes BLOB)",
            "CREATE TABLE child(parent INTEGER REFERENCES parent(id) DEFERRABLE INITIALLY DEFERRED)",
        ] {
            tx.execute(sql).await.unwrap();
        }
        tx.commit().await.unwrap();
    }
    /// Return owned results without retaining connection aliases.
    async fn read(store: &mut LocalStore, sql: &str) -> Vec<Vec<Value>> {
        let mut tx = store.begin_write().await.unwrap();
        let result = tx.query(sql).await.unwrap();
        tx.rollback().await.unwrap();
        result
    }
    /// Verify engine capabilities, persisted commits and complete explicit rollback.
    #[tokio::test]
    async fn capabilities_commit_reopen_and_explicit_rollback() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("store.db");
        let mut store = LocalStore::open(&path).await.unwrap();
        fixture(&mut store).await;
        println!(
            "native version/source: {:?}",
            read(&mut store, "SELECT sqlite_version(),sqlite_source_id()").await
        );
        let mut tx = store.begin_write().await.unwrap();
        tx.execute("INSERT INTO parent VALUES(1,'owned',x'00ff80')")
            .await
            .unwrap();
        tx.execute("INSERT INTO child VALUES(1)").await.unwrap();
        assert_eq!(
            tx.query("SELECT name,bytes,json_extract('{\"n\":7}', '$.n') FROM parent")
                .await
                .unwrap(),
            vec![vec![
                Value::Text("owned".into()),
                Value::Blob(vec![0, 255, 128]),
                Value::Integer(7)
            ]]
        );
        tx.commit().await.unwrap();
        drop(store);
        let mut store = LocalStore::open(&path).await.unwrap();
        assert_eq!(
            read(&mut store, "SELECT count(*) FROM child").await,
            vec![vec![Value::Integer(1)]]
        );
        let mut tx = store.begin_write().await.unwrap();
        tx.execute("INSERT INTO parent VALUES(2,'rollback',NULL)")
            .await
            .unwrap();
        tx.execute("INSERT INTO child VALUES(2)").await.unwrap();
        tx.rollback().await.unwrap();
        assert_eq!(
            read(&mut store, "SELECT id FROM parent").await,
            vec![vec![Value::Integer(1)]]
        );
        assert_eq!(
            read(&mut store, "PRAGMA integrity_check").await,
            vec![vec![Value::Text("ok".into())]]
        );
        assert!(!store.is_poisoned());
        assert!(
            LocalStore::open(temp.path().join("absent").join("db"))
                .await
                .is_err()
        );
    }
    /// A caught pre-SQL hash error must roll back the whole borrowed operation.
    #[tokio::test]
    async fn caught_hash_mismatch_rolls_back_prior_mutation_after_reopen() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("db");
        let mut store = LocalStore::open(&path).await.unwrap();
        fixture(&mut store).await;
        let mut tx = store.begin_write().await.unwrap();
        tx.execute("INSERT INTO parent VALUES(1,'must roll back',NULL)")
            .await
            .unwrap();
        let error = tx
            .verify_content_name(&"0".repeat(64), b"different bytes")
            .unwrap_err();
        assert_eq!(error.operation, "native content hash mismatch");
        let later = tx
            .execute("INSERT INTO parent VALUES(2,'also forbidden',NULL)")
            .await;
        let commit = tx.commit().await;
        drop(store);
        let mut reopened = LocalStore::open(&path).await.unwrap();
        assert_eq!(
            read(&mut reopened, "SELECT count(*) FROM parent").await,
            vec![vec![Value::Integer(0)]]
        );
        assert!(later.is_err());
        assert!(commit.is_err());
    }
    #[tokio::test]
    /// Every private domain entry point preserves a prior error without issuing further SQL.
    async fn latched_domain_helpers_preserve_the_first_failure() {
        let temp = tempfile::tempdir().unwrap();
        let mut store = LocalStore::open(temp.path().join("db")).await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        let sha1 = crate::content_hash::hex(&crate::content_hash::sha1(b"abc"));
        tx.verify_content_name(&sha1, b"abc").unwrap();
        let error = tx.verify_content_name("invalid", b"abc").unwrap_err();
        assert_eq!(
            tx.verify_content_name(&sha1, b"abc").unwrap_err().operation,
            error.operation
        );
        assert_eq!(
            tx.execute_bound("CREATE TABLE forbidden(id)", vec![])
                .await
                .unwrap_err()
                .operation,
            error.operation
        );
        assert_eq!(
            tx.query_bound("SELECT 1", vec![])
                .await
                .unwrap_err()
                .operation,
            error.operation
        );
        assert_eq!(
            tx.execute_each("CREATE TABLE forbidden(id)", vec![vec![]])
                .await
                .unwrap_err()
                .operation,
            error.operation
        );
        assert_eq!(
            tx.install_schema().await.unwrap_err().operation,
            error.operation
        );
        assert_eq!(
            tx.validate_catalog().await.unwrap_err().operation,
            error.operation
        );
        let principal = policy::Principal {
            repository: "wrong".into(),
            owner: "wrong".into(),
        };
        assert_eq!(
            tx.validate_principal(&principal)
                .await
                .unwrap_err()
                .operation,
            error.operation
        );
        assert_eq!(tx.commit().await.unwrap_err().operation, error.operation);
    }
    /// Verify a deferred constraint failure rolls back before connection reuse.
    #[tokio::test]
    async fn commit_failure_rolls_back_and_reuses_idle_connection() {
        let temp = tempfile::tempdir().unwrap();
        let mut store = LocalStore::open(temp.path().join("db")).await.unwrap();
        fixture(&mut store).await;
        let mut tx = store.begin_write().await.unwrap();
        tx.execute("INSERT INTO child VALUES(99)").await.unwrap();
        let error = tx.commit().await.unwrap_err();
        assert!(error.operation.contains("FOREIGN KEY"));
        assert_eq!(error.cleanup, None);
        assert!(!store.is_poisoned());
        assert!(store.connection.as_ref().unwrap().is_autocommit());
        assert_eq!(
            read(&mut store, "SELECT count(*) FROM child").await,
            vec![vec![Value::Integer(0)]]
        );
    }
    /// Preserve native COMMIT and independent typed cleanup causes after real writes.
    /// The rollback seam is a control failure, not a simulated disk failure.
    #[tokio::test]
    async fn checked_commit_retains_native_and_cleanup_causes_and_discards_connection() {
        use std::error::Error;
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("db");
        let mut store = LocalStore::open(&path).await.unwrap();
        fixture(&mut store).await;
        let mut tx = store.begin_write().await.unwrap();
        tx.execute("INSERT INTO parent VALUES(1,'lost',NULL)")
            .await
            .unwrap();
        tx.execute("INSERT INTO child VALUES(99)").await.unwrap();
        tx.fail_control = Some("ROLLBACK");
        let failure = tx.commit_checked().await.unwrap_err();
        assert!(failure.operation.operation.contains("FOREIGN KEY"));
        assert!(failure.operation.source().unwrap().is::<libsql::Error>());
        let cleanup = failure.cleanup.unwrap();
        assert_eq!(cleanup.operation, "injected control failure");
        let cause = cleanup
            .source()
            .unwrap()
            .downcast_ref::<std::io::Error>()
            .unwrap();
        assert_eq!(cause.kind(), std::io::ErrorKind::Other);
        assert_eq!(cause.to_string(), "injected ROLLBACK failure");
        assert!(store.is_poisoned());
        assert!(store.connection.is_none());
        assert!(store.begin_write().await.is_err());
        let mut reopened = LocalStore::open(&path).await.unwrap();
        assert_eq!(
            read(&mut reopened, "SELECT count(*) FROM parent").await,
            vec![vec![Value::Integer(0)]]
        );
        assert_eq!(
            read(&mut reopened, "SELECT count(*) FROM child").await,
            vec![vec![Value::Integer(0)]]
        );
        reopened
            .begin_write()
            .await
            .unwrap()
            .commit_checked()
            .await
            .unwrap();
    }
    /// Compose a real generic COMMIT failure with complete prepared-locator cleanup.
    /// This helper fixture does not establish native repository or registration admission.
    /// # Panics
    /// Panics if preparation, deferred-FK rollback, connection reuse or cleanup differs.
    #[tokio::test]
    async fn commit_failure_discards_prepared_locator_without_publication() {
        use crate::checkout_locator::{Locator, Prepared, prepare_directory};
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("db");
        let marker = temp.path().join("marker");
        let mut store = LocalStore::open(&path).await.unwrap();
        fixture(&mut store).await;
        prepare_directory(&marker).unwrap();
        let value = Locator::new(
            &path,
            "0123456789abcdef0123456789abcdef01234567".into(),
            "work".into(),
        )
        .unwrap();
        let prepared = Prepared::new(&marker, &value).unwrap();
        let entries = std::fs::read_dir(&marker)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect::<Vec<_>>();
        assert_eq!(entries.len(), 1);
        assert_eq!(crate::checkout_locator::read(&entries[0]).unwrap(), value);
        assert!(!marker.join("checkout.json").exists());
        let mut tx = store.begin_write().await.unwrap();
        tx.execute("INSERT INTO child VALUES(99)").await.unwrap();
        let error = tx.commit().await.unwrap_err();
        assert!(error.operation.contains("FOREIGN KEY"));
        assert_eq!(error.cleanup, None);
        assert!(!store.is_poisoned());
        assert!(store.connection.as_ref().unwrap().is_autocommit());
        assert_eq!(
            read(&mut store, "SELECT count(*) FROM child").await,
            vec![vec![Value::Integer(0)]]
        );
        drop(prepared);
        assert_eq!(std::fs::read_dir(&marker).unwrap().count(), 0);
        assert!(!marker.join("checkout.json").exists());
    }
    /// Verify cleanup failures retain the first error and poison the store.
    #[tokio::test]
    async fn failed_cleanup_preserves_original_and_poison_policy() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("db");
        let mut store = LocalStore::open(&path).await.unwrap();
        fixture(&mut store).await;
        let mut tx = store.begin_write().await.unwrap();
        tx.execute("INSERT INTO parent VALUES(1,'lost',NULL)")
            .await
            .unwrap();
        let original = tx
            .execute("INSERT INTO parent VALUES(1,'duplicate',NULL)")
            .await
            .unwrap_err();
        tx.fail_control = Some("ROLLBACK");
        let failure = tx.commit().await.unwrap_err();
        assert_eq!(failure.operation, original.operation);
        assert_eq!(failure.cleanup.as_deref(), Some("injected control failure"));
        assert!(failure.to_string().contains("cleanup:"));
        assert!(store.is_poisoned());
        assert!(store.begin_write().await.is_err());
        let mut other = LocalStore::open(&path).await.unwrap();
        assert_eq!(
            read(&mut other, "SELECT count(*) FROM parent").await,
            vec![vec![Value::Integer(0)]]
        );
        let mut tx = other.begin_write().await.unwrap();
        tx.fail_control = Some("ROLLBACK");
        assert!(tx.rollback().await.is_err());
        assert!(other.is_poisoned());
    }
    /// Verify owner destruction releases the writer and prevents store reuse.
    #[tokio::test]
    async fn dropped_owner_releases_aliases_and_poisoned_store() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("db");
        let mut store = LocalStore::open(&path).await.unwrap();
        fixture(&mut store).await;
        let mut tx = store.begin_write().await.unwrap();
        tx.execute("INSERT INTO parent VALUES(1,'first',x'00ff')")
            .await
            .unwrap();
        tx.execute("INSERT INTO parent VALUES(2,'second',x'80')")
            .await
            .unwrap();
        let owned = tx
            .query("SELECT name,bytes FROM parent ORDER BY id")
            .await
            .unwrap();
        drop(tx);
        assert!(store.is_poisoned());
        assert_eq!(owned.len(), 2);
        let mut other = LocalStore::open(&path).await.unwrap();
        assert_eq!(
            read(&mut other, "SELECT count(*) FROM parent").await,
            vec![vec![Value::Integer(0)]]
        );
        other.begin_write().await.unwrap().commit().await.unwrap();
    }
    /// Verify memory fixtures retain settings and transaction behavior without WAL.
    #[tokio::test]
    async fn memory_retains_one_connection_and_excludes_wal_only() {
        let mut store = LocalStore::open_inner(":memory:", false).await.unwrap();
        fixture(&mut store).await;
        assert_eq!(
            read(&mut store, "PRAGMA journal_mode").await,
            vec![vec![Value::Text("memory".into())]]
        );
        let mut tx = store.begin_write().await.unwrap();
        tx.execute("INSERT INTO parent VALUES(1,'memory',x'ff00')")
            .await
            .unwrap();
        tx.commit().await.unwrap();
        assert_eq!(
            read(&mut store, "SELECT bytes FROM parent").await,
            vec![vec![Value::Blob(vec![255, 0])]]
        );
        let mut tx = store.begin_write().await.unwrap();
        tx.execute("DELETE FROM parent").await.unwrap();
        tx.rollback().await.unwrap();
        assert_eq!(
            read(&mut store, "SELECT count(*) FROM parent").await,
            vec![vec![Value::Integer(1)]]
        );
        assert_eq!(
            read(&mut store, "SELECT json_extract('{\"n\":7}', '$.n')").await,
            vec![vec![Value::Integer(7)]]
        );
        assert_eq!(
            read(&mut store, "PRAGMA integrity_check").await,
            vec![vec![Value::Text("ok".into())]]
        );
        let mut tx = store.begin_write().await.unwrap();
        assert!(
            tx.execute("INSERT INTO parent VALUES(1,'duplicate',NULL)")
                .await
                .is_err()
        );
        assert!(tx.commit().await.is_err());
        let mut tx = store.begin_write().await.unwrap();
        tx.execute("INSERT INTO child VALUES(99)").await.unwrap();
        assert!(tx.commit().await.is_err());
        assert_eq!(
            read(&mut store, "SELECT count(*) FROM child").await,
            vec![vec![Value::Integer(0)]]
        );
        drop(store.begin_write().await.unwrap());
        assert!(store.is_poisoned());
    }
    /// Verify cancellation rolls back before commit and preserves completed commits.
    #[tokio::test]
    async fn cancellation_at_controlled_await_rolls_back_but_after_commit_preserves() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("db");
        let mut initial = LocalStore::open(&path).await.unwrap();
        fixture(&mut initial).await;
        drop(initial);
        for (id, commit, cancel) in [
            (1, false, true),
            (2, true, true),
            (5, false, false),
            (6, true, false),
        ] {
            let task_path = path.clone();
            let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
            let (resume_tx, resume_rx) = tokio::sync::oneshot::channel();
            let task = tokio::spawn(async move {
                let mut store = LocalStore::open(task_path).await.unwrap();
                let mut tx = store.begin_write().await.unwrap();
                tx.execute(&format!(
                    "INSERT INTO parent VALUES({id},'owner-{id}',NULL)"
                ))
                .await
                .unwrap();
                if commit {
                    tx.commit().await.unwrap();
                    ready_tx.send(()).unwrap();
                    resume_rx.await.unwrap();
                } else {
                    ready_tx.send(()).unwrap();
                    resume_rx.await.unwrap();
                    tx.rollback().await.unwrap();
                }
            });
            ready_rx.await.unwrap();
            if cancel {
                task.abort();
                assert!(task.await.unwrap_err().is_cancelled());
            } else {
                resume_tx.send(()).unwrap();
                task.await.unwrap();
            }
            let mut other = LocalStore::open(&path).await.unwrap();
            let mut tx = other.begin_write().await.unwrap();
            let competitor = id + 2;
            tx.execute(&format!(
                "INSERT INTO parent VALUES({competitor},'competitor-{competitor}',NULL)"
            ))
            .await
            .unwrap();
            tx.commit().await.unwrap();
        }
        let mut reopened = LocalStore::open(&path).await.unwrap();
        assert_eq!(
            read(&mut reopened, "SELECT id FROM parent ORDER BY id").await,
            vec![
                vec![Value::Integer(2)],
                vec![Value::Integer(3)],
                vec![Value::Integer(4)],
                vec![Value::Integer(6)],
                vec![Value::Integer(7)],
                vec![Value::Integer(8)]
            ]
        );
    }
    /// Verify independent writers contend while a WAL reader sees committed state.
    #[test]
    fn writers_on_os_threads_and_wal_reader() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("db");
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let mut store = LocalStore::open(&path).await.unwrap();
            fixture(&mut store).await;
            let mut tx = store.begin_write().await.unwrap();
            tx.execute("INSERT INTO parent VALUES(1,'pending',NULL)")
                .await
                .unwrap();
            let thread_path = path.clone();
            let (observed_tx, observed_rx) = std::sync::mpsc::channel();
            let (release_tx, release_rx) = std::sync::mpsc::channel();
            let writer = std::thread::spawn(move || {
                tokio::runtime::Runtime::new().unwrap().block_on(async {
                    let mut other = LocalStore::open(&thread_path).await.unwrap();
                    other
                        .connection
                        .as_ref()
                        .unwrap()
                        .busy_timeout(Duration::ZERO)
                        .unwrap();
                    assert_eq!(
                        materialize(
                            other.connection.as_ref().unwrap(),
                            "SELECT count(*) FROM parent"
                        )
                        .await
                        .unwrap(),
                        vec![vec![Value::Integer(0)]]
                    );
                    assert!(other.begin_write().await.is_err());
                    assert!(other.is_poisoned());
                    observed_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                    let mut other = LocalStore::open(&thread_path).await.unwrap();
                    assert_eq!(
                        read(&mut other, "SELECT count(*) FROM parent").await,
                        vec![vec![Value::Integer(1)]]
                    );
                    let mut tx = other.begin_write().await.unwrap();
                    tx.execute("INSERT INTO parent VALUES(2,'thread',NULL)")
                        .await
                        .unwrap();
                    tx.commit().await.unwrap();
                });
            });
            observed_rx.recv().unwrap();
            tx.commit().await.unwrap();
            release_tx.send(()).unwrap();
            writer.join().unwrap();
            assert_eq!(
                read(&mut store, "SELECT count(*) FROM parent").await,
                vec![vec![Value::Integer(2)]]
            );
        });
    }
    /// Verify query failures latch and explicit rollback retains the engine cause.
    #[tokio::test]
    async fn preparation_and_step_failures_latch_and_explicit_rollback_keeps_cause() {
        use std::error::Error;
        let temp = tempfile::tempdir().unwrap();
        let mut store = LocalStore::open(temp.path().join("db")).await.unwrap();
        fixture(&mut store).await;
        for query in [
            "SELECT no_such_column FROM parent",
            "SELECT json_extract('malformed', '$.n')",
        ] {
            let mut tx = store.begin_write().await.unwrap();
            tx.execute("INSERT INTO parent VALUES(1,'must roll back',NULL)")
                .await
                .unwrap();
            let error = tx.query(query).await.unwrap_err();
            assert!(error.source().is_some());
            assert_eq!(error.to_string(), error.operation);
            assert!(tx.query("SELECT 1").await.is_err());
            assert_eq!(tx.rollback().await.unwrap_err().operation, error.operation);
            assert!(!store.is_poisoned());
            assert_eq!(
                read(&mut store, "SELECT count(*) FROM parent").await,
                vec![vec![Value::Integer(0)]]
            );
        }
        let mut tx = store.begin_write().await.unwrap();
        tx.fail_control = Some("COMMIT");
        assert!(tx.commit().await.is_err());
        assert!(!store.is_poisoned());
        let tx = store.begin_write().await.unwrap();
        drop(tx.commit());
        assert!(store.is_poisoned());
        let mut store = LocalStore::open(temp.path().join("db")).await.unwrap();
        let tx = store.begin_write().await.unwrap();
        drop(tx.rollback());
        assert!(store.is_poisoned());
    }
    /// Verify configuration disagreement and inconsistent termination reject reuse.
    #[tokio::test]
    async fn configuration_mismatch_and_inconsistent_state_are_errors() {
        let temp = tempfile::tempdir().unwrap();
        assert!(
            LocalStore::open_inner(temp.path().join("file"), false)
                .await
                .is_err()
        );
        // The native filename adapter treats this as a literal file, not URI/memory syntax.
        let literal = temp.path().join(":memory:");
        let mut literal_store = LocalStore::open(&literal).await.unwrap();
        let mut tx = literal_store.begin_write().await.unwrap();
        tx.execute("CREATE TABLE literal_path(value)")
            .await
            .unwrap();
        tx.execute("INSERT INTO literal_path VALUES(17)")
            .await
            .unwrap();
        tx.commit().await.unwrap();
        drop(literal_store);
        assert!(literal.is_file());
        let mut reopened = LocalStore::open(&literal).await.unwrap();
        assert_eq!(
            read(&mut reopened, "SELECT value FROM literal_path").await,
            vec![vec![Value::Integer(17)]]
        );
        drop(reopened);
        let mut store = LocalStore::open(temp.path().join("db")).await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        assert!(tx.restore().is_err());
        tx.rollback().await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        tx.execute("CREATE TABLE auto_rollback(id UNIQUE)")
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        tx.execute("INSERT INTO auto_rollback VALUES(1)")
            .await
            .unwrap();
        assert!(
            tx.execute("INSERT OR ROLLBACK INTO auto_rollback VALUES(1)")
                .await
                .is_err()
        );
        assert!(tx.connection().is_autocommit());
        assert!(tx.rollback().await.is_err());
        assert!(!store.is_poisoned());
        let mut tx = store.begin_write().await.unwrap();
        tx.execute("INSERT INTO auto_rollback VALUES(1)")
            .await
            .unwrap();
        assert!(
            tx.execute("INSERT OR ROLLBACK INTO auto_rollback VALUES(1)")
                .await
                .is_err()
        );
        tx.fail_control = Some("ROLLBACK");
        // SQLite already rolled back, so no rollback command should be attempted.
        assert!(tx.commit().await.unwrap_err().cleanup.is_none());
        assert!(!store.is_poisoned());
    }
    /// Verify explicit rollback reports both the first error and cleanup failure.
    #[tokio::test]
    async fn explicit_rollback_cleanup_failure_retains_first_error() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("db");
        let mut store = LocalStore::open(&path).await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        let error = tx.query("SELECT absent").await.unwrap_err();
        tx.fail_control = Some("ROLLBACK");
        let failure = tx.rollback().await.unwrap_err();
        assert_eq!(failure.operation, error.operation);
        assert_eq!(failure.cleanup.as_deref(), Some("injected control failure"));
        assert!(store.is_poisoned());
        let mut reopened = LocalStore::open(&path).await.unwrap();
        reopened
            .begin_write()
            .await
            .unwrap()
            .rollback()
            .await
            .unwrap();
    }
    #[tokio::test]
    /// Reject embedded NUL filenames on file and memory routes with their original cause.
    async fn embedded_nul_path_returns_error_with_original_cause() {
        use std::error::Error;
        for file in [true, false] {
            let result = LocalStore::open_inner("bad\0name.db", file).await;
            let error = result
                .err()
                .expect("embedded NUL path must return an error");
            assert!(error.operation.contains("path"));
            let cause = error
                .source()
                .unwrap()
                .downcast_ref::<std::ffi::NulError>()
                .unwrap();
            assert_eq!(cause.nul_position(), 3);
            assert!(error.cleanup.is_none());
        }
    }

    #[tokio::test]
    /// Preserve SQLite temporary-file semantics and ordinary native file behavior.
    async fn path_validation_preserves_empty_and_valid_file_behavior() {
        use std::error::Error;
        let error = LocalStore::open("")
            .await
            .err()
            .expect("temporary database cannot satisfy required WAL mode");
        assert_eq!(
            error.operation,
            "configuration disagreement: PRAGMA journal_mode"
        );
        assert!(error.source().is_none());
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("valid.db");
        let mut store = LocalStore::open(&path).await.unwrap();
        store.begin_write().await.unwrap().commit().await.unwrap();
        assert!(path.is_file());
    }

    /// Open a store that holds one read snapshot of a file.
    /// # Arguments
    /// * `path` - The database file.
    /// # Returns
    /// The read store.
    async fn reader(path: &Path) -> LocalStore {
        LocalStore::open_observed(path, true, None, Access::Read)
            .await
            .unwrap()
    }

    /// A read store reads one snapshot for its whole life. A commit of another store
    /// runs beside it without waiting, and the reader sees the old state until it is
    /// dropped. A new reader sees the new state.
    /// # Panics
    /// Panics if the writer waits, or a reader sees a mixed or a later state.
    #[tokio::test]
    async fn a_read_store_keeps_one_snapshot_while_another_store_commits() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("db");
        let mut writer = LocalStore::open(&path).await.unwrap();
        fixture(&mut writer).await;
        let mut tx = writer.begin_write().await.unwrap();
        tx.execute("INSERT INTO parent VALUES(1,'old',NULL)")
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let mut old = reader(&path).await;
        // The writer gives up at once if it has to wait for the reader.
        writer
            .connection
            .as_ref()
            .unwrap()
            .busy_timeout(std::time::Duration::ZERO)
            .unwrap();
        let mut tx = writer.begin_write().await.unwrap();
        tx.execute("INSERT INTO parent VALUES(2,'new',NULL)")
            .await
            .unwrap();
        tx.execute("UPDATE parent SET name='changed' WHERE id=1")
            .await
            .unwrap();
        tx.commit().await.unwrap();
        for _ in 0..2 {
            let mut tx = old.begin_read().await.unwrap();
            assert_eq!(
                tx.query("SELECT id,name FROM parent ORDER BY id")
                    .await
                    .unwrap(),
                vec![vec![Value::Integer(1), Value::Text("old".into())]]
            );
            tx.commit().await.unwrap();
        }
        assert!(!old.is_poisoned());
        let mut new = reader(&path).await;
        let mut tx = new.begin_read().await.unwrap();
        assert_eq!(
            tx.query("SELECT id,name FROM parent ORDER BY id")
                .await
                .unwrap(),
            vec![
                vec![Value::Integer(1), Value::Text("changed".into())],
                vec![Value::Integer(2), Value::Text("new".into())]
            ]
        );
        tx.rollback().await.unwrap();
    }

    /// A read store refuses each write and stays usable. `begin_write` refuses before
    /// it takes the connection, and SQLite refuses a write statement inside a read.
    /// # Panics
    /// Panics if a write passes or the refusal poisons the store.
    #[tokio::test]
    async fn a_read_store_refuses_every_write() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("db");
        let mut writer = LocalStore::open(&path).await.unwrap();
        fixture(&mut writer).await;
        drop(writer);
        let mut store = reader(&path).await;
        assert_eq!(
            store.begin_write().await.err().unwrap().operation,
            READ_ONLY
        );
        assert!(!store.is_poisoned());
        let mut tx = store.begin_read().await.unwrap();
        let error = tx
            .execute("INSERT INTO parent VALUES(1,'forbidden',NULL)")
            .await
            .unwrap_err();
        assert!(error.operation.contains("readonly"), "{}", error.operation);
        assert_eq!(tx.commit().await.unwrap_err().operation, error.operation);
        assert!(!store.is_poisoned());
        let mut tx = store.begin_read().await.unwrap();
        assert_eq!(
            tx.query("SELECT count(*) FROM parent").await.unwrap(),
            vec![vec![Value::Integer(0)]]
        );
        tx.commit().await.unwrap();
        drop(store);
        let mut store = LocalStore::open(&path).await.unwrap();
        assert_eq!(
            read(&mut store, "SELECT count(*) FROM parent").await,
            vec![vec![Value::Integer(0)]]
        );
    }

    /// A read transaction of a write store waits for no writer, sees no change of the
    /// writer, and refuses a write. Its end clears `query_only`, so a later write of the
    /// same store passes.
    /// # Panics
    /// Panics if the read waits, sees the open change, writes, or blocks a later write.
    #[tokio::test]
    async fn a_read_beside_a_held_writer_neither_waits_nor_writes() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("db");
        let mut writer = LocalStore::open(&path).await.unwrap();
        fixture(&mut writer).await;
        let mut store = LocalStore::open(&path).await.unwrap();
        // The read gives up at once if it has to wait for the writer.
        store
            .connection
            .as_ref()
            .unwrap()
            .busy_timeout(std::time::Duration::ZERO)
            .unwrap();
        let mut held = writer.begin_write().await.unwrap();
        held.execute("INSERT INTO parent VALUES(1,'open',NULL)")
            .await
            .unwrap();
        let mut tx = store.begin_read().await.unwrap();
        assert_eq!(
            tx.query("SELECT count(*) FROM parent").await.unwrap(),
            vec![vec![Value::Integer(0)]]
        );
        assert!(
            tx.execute("DELETE FROM parent")
                .await
                .unwrap_err()
                .operation
                .contains("readonly")
        );
        assert!(tx.rollback().await.is_err());
        assert!(!store.is_poisoned());
        held.commit().await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        tx.execute("INSERT INTO parent VALUES(2,'later',NULL)")
            .await
            .unwrap();
        tx.commit().await.unwrap();
        assert_eq!(
            read(&mut store, "SELECT count(*) FROM parent").await,
            vec![vec![Value::Integer(2)]]
        );
        assert_eq!(
            read(&mut store, "PRAGMA query_only").await,
            vec![vec![Value::Integer(0)]]
        );
    }

    /// A read store changes no journal mode. It reads a file in the rollback journal
    /// mode as it is, and a later write store sets WAL again.
    /// # Panics
    /// Panics if the reader changes the mode or refuses the file.
    #[tokio::test]
    async fn a_read_store_keeps_the_journal_mode_that_it_finds() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("db");
        let mut writer = LocalStore::open(&path).await.unwrap();
        fixture(&mut writer).await;
        drop(writer);
        let database = Builder::new_local(&path).build().await.unwrap();
        let other = database.connect().unwrap();
        materialize(&other, "PRAGMA journal_mode=DELETE")
            .await
            .unwrap();
        drop(other);
        let bytes = std::fs::read(&path).unwrap();
        let mut store = reader(&path).await;
        let mut tx = store.begin_read().await.unwrap();
        assert_eq!(
            tx.query("PRAGMA journal_mode").await.unwrap(),
            vec![vec![Value::Text("delete".into())]]
        );
        tx.commit().await.unwrap();
        drop(store);
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        let mut store = LocalStore::open(&path).await.unwrap();
        assert_eq!(
            read(&mut store, "PRAGMA journal_mode").await,
            vec![vec![Value::Text("wal".into())]]
        );
    }

    /// `vacuum` and `checkpoint` refuse a read store and a poisoned store, and a
    /// checkpoint result of another shape is refused.
    /// # Panics
    /// Panics if a refused store runs either, or an invalid result passes.
    #[tokio::test]
    async fn vacuum_and_checkpoint_refuse_a_read_or_poisoned_store() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("db");
        drop(LocalStore::open(&path).await.unwrap());
        let mut store = reader(&path).await;
        assert_eq!(store.vacuum(true).await.unwrap_err().operation, READ_ONLY);
        assert_eq!(
            store.checkpoint(true).await.unwrap_err().operation,
            READ_ONLY
        );
        let mut store = LocalStore::open(&path).await.unwrap();
        assert!(store.checkpoint(false).await.unwrap());
        store.vacuum(true).await.unwrap();
        drop(store.connection.take());
        assert_eq!(
            store.vacuum(true).await.unwrap_err().operation,
            "store poisoned"
        );
        assert_eq!(
            store.checkpoint(true).await.unwrap_err().operation,
            "store poisoned"
        );
        let invalid = "wal_checkpoint result invalid";
        assert_eq!(checkpoint_done(&[]).unwrap_err().operation, invalid);
        assert_eq!(
            checkpoint_done(&[vec![Value::Null]]).unwrap_err().operation,
            invalid
        );
        assert!(
            !checkpoint_done(&[vec![
                Value::Integer(1),
                Value::Integer(0),
                Value::Integer(0)
            ]])
            .unwrap()
        );
    }

    /// A `VACUUM` that does not wait gives up at once on the write lock of another
    /// connection, and keeps the busy timeout for the next statement.
    /// # Panics
    /// Panics if the `VACUUM` waits, fails or runs beside the lock.
    #[tokio::test]
    async fn a_vacuum_that_does_not_wait_gives_up_on_a_held_lock() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("db");
        let mut store = LocalStore::open(&path).await.unwrap();
        let mut other = LocalStore::open(&path).await.unwrap();
        let held = other.begin_write().await.unwrap();
        let start = std::time::Instant::now();
        assert!(!store.vacuum(false).await.unwrap());
        assert!(start.elapsed() < Duration::from_secs(5));
        assert_eq!(
            materialize(store.connection.as_ref().unwrap(), "PRAGMA busy_timeout")
                .await
                .unwrap(),
            vec![vec![Value::Integer(15_000)]]
        );
        held.rollback().await.unwrap();
        assert!(store.vacuum(false).await.unwrap());
        assert!(store.vacuum(true).await.unwrap());
    }

    /// A read inside the snapshot that finds the snapshot ended refuses and poisons the
    /// store, and a snapshot that cannot begin poisons the store.
    /// # Panics
    /// Panics if an ended snapshot passes, or a failed one leaves a usable store.
    #[tokio::test]
    async fn a_lost_or_failed_snapshot_poisons_the_store() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("db");
        drop(LocalStore::open(&path).await.unwrap());
        let mut store = reader(&path).await;
        let mut tx = store.begin_read().await.unwrap();
        tx.execute("ROLLBACK").await.unwrap();
        assert_eq!(
            tx.commit().await.unwrap_err().operation,
            "the read snapshot ended early"
        );
        assert!(store.is_poisoned());
        assert!(store.begin_read().await.is_err());
        assert_eq!(
            store.begin_snapshot().await.unwrap_err().operation,
            "store poisoned"
        );
        let mut store = reader(&path).await;
        // A second BEGIN inside the snapshot fails, as a snapshot that cannot begin does.
        assert!(store.begin_snapshot().await.is_err());
        assert!(store.is_poisoned());
        assert!(store.connection.is_none());
    }
}

#[cfg(test)]
#[path = "../tests/support/storage_composition.rs"]
mod composition_tests;

#[cfg(test)]
#[path = "../tests/support/storage_dates.rs"]
mod date_tests;
