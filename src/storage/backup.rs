//! Copy a repository file into a backup, and copy a backup back over the repository.
//!
//! A backup is the `VACUUM INTO` copy that `fossil backup` makes. SQLite reads one
//! snapshot of the repository for it, so a writer of another process can run beside
//! the copy, and the copy holds every commit before the snapshot and none after it.
//! The copy goes to a new file beside the target, and a rename or a hard link then
//! publishes it, so a failed copy never leaves a partial backup or loses an older one.
//!
//! A restore writes the pages of a backup into the repository through the online
//! backup API of SQLite, in one write transaction of the repository. SQLite takes the
//! write lock and writes through the write-ahead log of the repository, so a `-wal` or
//! `-shm` file beside the repository stays valid, and another process sees the old
//! file or the restored one, never a mix. The pages come from a private copy of the
//! backup that holds the lock against stock Fossil of the repository, so a restore
//! keeps that lock in its one write. A missing repository takes the lock of the backup.
//!
//! Both use the one SQLite engine of the vendored libSQL provider.
//!
//! ## Recommendations
//! Keep every write of a backup to a new file of the target folder. Keep the restore
//! inside SQLite, and never copy bytes over a repository file that a connection may
//! hold open. Never open the repository file with the file system while this process
//! has an open connection of SQLite to it. The close of that file drops the locks of
//! SQLite, and a write of another process can then go into a log that the restore
//! discards.
use super::{
    AdmissionLimits, LocalOwnerRepository, StorageError,
    repository::{BACKUP_CAUSE, GUARD, MARK_GUARD, MARK_UNWIPED, RESTORE_CAUSE, UNWIPED},
    schema::{FOSSIL_LOCK, FOSSIL_LOCKED, FOSSIL_UNLOCK},
};
use libsql_ffi as ffi;
use std::{
    collections::BTreeSet,
    ffi::{CStr, CString, c_int},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

/// What a backup wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupSummary {
    /// The backup file.
    pub file: PathBuf,
    /// The size of the backup file in bytes.
    pub bytes: u64,
    /// The project code of the repository, from its `config` table.
    pub repository_id: String,
}

/// What a restore wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreSummary {
    /// The project code of the repository and of the backup.
    pub repository_id: String,
    /// The checkouts that the repository registered before the restore and the backup
    /// lacks, in order. The `.gossil` folder of each still names the repository.
    pub lost_checkouts: Vec<String>,
    /// The copy of the repository from just before the restore, or `None` when the
    /// repository file was missing.
    pub kept: Option<PathBuf>,
    /// Whether the restored repository is locked against stock Fossil. A restore keeps
    /// the lock state of the repository, and takes the state of the backup only when
    /// the repository file was missing.
    pub locked: bool,
    /// Whether the backup is locked against stock Fossil.
    pub backup_locked: bool,
    /// The copies of a backup that a restore which stopped left beside the repository,
    /// and that this restore removed. The function `remove_stale_copies` says which
    /// files it removes.
    pub removed: Vec<PathBuf>,
    /// The folder of a checkout of the restored repository that holds the repository
    /// file, so that the copy from before the restore lies in that checkout too.
    pub inside_checkout: Option<PathBuf>,
    /// Whether the restored SQLite file holds the row of an unfinished wipe of a purge,
    /// from the backup or from the SQLite file that the restore replaced.
    pub unwiped: bool,
}

/// One connection of the vendored SQLite engine, closed on drop.
struct Raw {
    /// The open handle, never null.
    db: *mut ffi::sqlite3,
}

impl Drop for Raw {
    /// Close the handle. The last connection of a WAL file moves the log into the file.
    fn drop(&mut self) {
        // SAFETY: the handle came from sqlite3_open_v2 and is closed once.
        unsafe {
            ffi::sqlite3_close_v2(self.db);
        }
    }
}

/// The query that gives one row for a file with a Gossil table or a private artifact.
const GOSSIL_FILE: &str = "SELECT 1 WHERE EXISTS (SELECT 1 FROM sqlite_schema WHERE name GLOB 'g_*') OR EXISTS (SELECT 1 FROM private)";

/// Make the wrapper of a failure, with the message of Gossil.
/// # Arguments
/// * `message` - What failed.
/// # Returns
/// A function that wraps a failure in a [`StorageError`] with `message`.
fn caused<E: std::error::Error + Send + Sync + 'static>(
    message: impl Into<String>,
) -> impl FnOnce(E) -> StorageError {
    let message = message.into();
    move |error| StorageError::caused(message, error)
}

/// Keep a lock error as it is, so the CLI runs the command once more, and turn any
/// other failure into a refusal.
/// # Arguments
/// * `error` - The failure.
/// * `refusal` - Makes the refusal from the failure.
/// # Returns
/// The lock error, or the refusal.
fn unless_locked(
    error: StorageError,
    refusal: impl FnOnce(&StorageError) -> String,
) -> StorageError {
    if crate::vcs_open::is_locked(&error) {
        return error;
    }
    StorageError::state(refusal(&error))
}

/// Give the folder of a file, with `.` for a bare file name.
/// # Arguments
/// * `file` - The file.
/// # Returns
/// The folder.
fn folder_of(file: &Path) -> PathBuf {
    match file.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => PathBuf::from("."),
    }
}

impl Raw {
    /// Open a database file by its bytes, with no URI meaning unless `flags` hold
    /// `SQLITE_OPEN_URI`.
    /// # Arguments
    /// * `path` - The database file.
    /// * `flags` - The open flags of SQLite.
    /// # Returns
    /// The connection, with the busy timeout of every Gossil connection.
    /// # Errors
    /// Refuses a path with NUL, and gives the failure of SQLite.
    fn open(path: &Path, flags: c_int) -> Result<Self, StorageError> {
        let name = CString::new(path.as_os_str().as_encoded_bytes())
            .map_err(caused("invalid local database path"))?;
        let mut db = std::ptr::null_mut();
        // SAFETY: the name is NUL-terminated, and db receives the handle.
        let code = unsafe { ffi::sqlite3_open_v2(name.as_ptr(), &mut db, flags, std::ptr::null()) };
        // A null handle, when SQLite cannot allocate one, is closed as a no-op.
        let raw = Self { db };
        if code != ffi::SQLITE_OK {
            return Err(raw.error(code));
        }
        // SAFETY: the handle is open.
        unsafe {
            ffi::sqlite3_busy_timeout(raw.db, super::BUSY_TIMEOUT_MS as c_int);
        }
        Ok(raw)
    }

    /// Make the error of a failed call, with the message and extended code of SQLite.
    ///
    /// A step of a backup object leaves its failure out of the connection, so the error
    /// code of the connection can differ from `code`. Then the error takes `code`, and
    /// the text of `code` from `sqlite3_errstr`, such as `database is locked`.
    /// # Arguments
    /// * `code` - The result code of the call.
    /// # Returns
    /// An error whose source is the [`libsql::Error::SqliteFailure`] of the code, so
    /// that the CLI tells a lock timeout from other failures.
    fn error(&self, code: c_int) -> StorageError {
        // SAFETY: the handle is open, and SQLite owns the message.
        let (extended, message) = unsafe {
            (
                ffi::sqlite3_extended_errcode(self.db),
                CStr::from_ptr(ffi::sqlite3_errmsg(self.db))
                    .to_string_lossy()
                    .into_owned(),
            )
        };
        // A step of a backup object gives its failure only as the result code, and
        // leaves the connection without it, so take the text of the code itself.
        let (code, message) = if (extended ^ code) & 0xff == 0 {
            (extended, message)
        } else {
            // SAFETY: SQLite owns the static text of each result code.
            let text = unsafe { CStr::from_ptr(ffi::sqlite3_errstr(code)) };
            (code, text.to_string_lossy().into_owned())
        };
        StorageError::from(libsql::Error::SqliteFailure(code, message))
    }

    /// Run one statement with text parameters, and give the first column of each row.
    /// # Arguments
    /// * `sql` - One statement.
    /// * `params` - The text of each parameter, in order.
    /// # Returns
    /// The first column of each row as text, or `None` for NULL.
    /// # Errors
    /// Gives the failure of SQLite.
    fn rows(&self, sql: &str, params: &[&str]) -> Result<Vec<Option<String>>, StorageError> {
        let sql = CString::new(sql).map_err(caused("invalid SQL"))?;
        let mut statement = std::ptr::null_mut();
        // SAFETY: the handle is open, and the SQL is NUL-terminated.
        let code = unsafe {
            ffi::sqlite3_prepare_v2(
                self.db,
                sql.as_ptr(),
                -1,
                &mut statement,
                std::ptr::null_mut(),
            )
        };
        if code != ffi::SQLITE_OK {
            return Err(self.error(code));
        }
        let result = (|| {
            for (index, param) in params.iter().enumerate() {
                // SAFETY: SQLite copies the text, whose length is given.
                let code = unsafe {
                    ffi::sqlite3_bind_text(
                        statement,
                        index as c_int + 1,
                        param.as_ptr().cast(),
                        param.len() as c_int,
                        ffi::SQLITE_TRANSIENT(),
                    )
                };
                if code != ffi::SQLITE_OK {
                    return Err(self.error(code));
                }
            }
            let mut rows = Vec::new();
            loop {
                // SAFETY: the statement is prepared and bound.
                match unsafe { ffi::sqlite3_step(statement) } {
                    ffi::SQLITE_ROW => {
                        // SAFETY: the row is current, and column 0 exists in each query.
                        let text = unsafe { ffi::sqlite3_column_text(statement, 0) };
                        rows.push((!text.is_null()).then(|| {
                            // SAFETY: SQLite gives NUL-terminated text that lives until the next step.
                            unsafe { CStr::from_ptr(text.cast()) }
                                .to_string_lossy()
                                .into_owned()
                        }));
                    }
                    ffi::SQLITE_DONE => return Ok(rows),
                    code => return Err(self.error(code)),
                }
            }
        })();
        // SAFETY: the statement is finalized once.
        unsafe {
            ffi::sqlite3_finalize(statement);
        }
        result
    }

    /// Read the project code of a Fossil repository.
    /// # Returns
    /// The `project-code` row of `config`.
    /// # Errors
    /// Gives the failure of SQLite, such as `file is not a database`, and refuses a
    /// file with no project code.
    fn project_code(&self) -> Result<String, StorageError> {
        match self
            .rows("SELECT value FROM config WHERE name='project-code'", &[])?
            .as_slice()
        {
            [Some(code)] => Ok(code.clone()),
            _ => Err(StorageError::state("the file has no project code")),
        }
    }

    /// Say whether the file holds the lock against stock Fossil of `gos v lock`.
    /// # Returns
    /// True when the file holds the trigger `user`.
    /// # Errors
    /// Gives the failure of SQLite.
    fn locked(&self) -> Result<bool, StorageError> {
        Ok(self.rows(FOSSIL_LOCKED, &[])? == [Some("1".to_owned())])
    }

    /// Read the IDs of the registered checkouts, or none when the file lacks the table.
    /// # Returns
    /// The checkout IDs of `g_checkout`.
    fn checkouts(&self) -> BTreeSet<String> {
        self.rows("SELECT checkout_id FROM g_checkout", &[])
            .map(|rows| rows.into_iter().flatten().collect())
            .unwrap_or_default()
    }

    /// Give the folder of each registered checkout, or none for a file with no table
    /// `g_checkout`.
    /// # Returns
    /// The root folders of `g_checkout`, sorted by path.
    fn roots(&self) -> Vec<PathBuf> {
        self.rows("SELECT root FROM g_checkout ORDER BY root", &[])
            .map(|rows| rows.into_iter().flatten().map(PathBuf::from).collect())
            .unwrap_or_default()
    }
}

/// Say whether a file name is that of a copy of a backup for a restore, and give the
/// process ID in it.
/// # Arguments
/// * `name` - The file name, such as `.restore-123-456` or `.restore-123-456-wal`.
/// # Returns
/// The process ID of the restore that made the copy, or `None` for another name.
fn restore_copy_pid(name: &str) -> Option<i32> {
    let mut base = name.strip_prefix(".restore-")?;
    for tail in ["-wal", "-shm", "-journal"] {
        if let Some(rest) = base.strip_suffix(tail) {
            base = rest;
            break;
        }
    }
    let (pid, nanos) = base.split_once('-')?;
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    (digits(pid) && digits(nanos))
        .then(|| pid.parse().ok())
        .flatten()
}

/// Remove each copy of a backup that a restore which stopped, such as one that was
/// killed, left in the folder of the repository.
///
/// The function removes a file only when it can prove that a restore of this user made
/// the file and stopped. The proof needs each of these facts:
///
/// - The name is `.restore-PID-NANOS`, with or without `-wal`, `-shm` or `-journal`.
/// - The file is a regular file of this user, of mode 0600.
/// - No process has the ID `PID`.
///
/// Each other file stays, also a copy of a restore that still runs.
/// # Arguments
/// * `folder` - The folder of the repository.
/// # Returns
/// The files that it removed, in name order.
fn remove_stale_copies(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    // SAFETY: geteuid has no precondition and cannot fail.
    let user = unsafe { libc::geteuid() };
    let mut removed: Vec<PathBuf> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let pid = restore_copy_pid(name.to_str()?)?;
            let facts = std::fs::symlink_metadata(entry.path()).ok()?;
            let own = facts.file_type().is_file()
                && facts.uid() == user
                && facts.mode() & 0o7777 == 0o600;
            // SAFETY: a signal of 0 only asks whether the process exists.
            let gone = pid > 0
                && pid != std::process::id() as i32
                && unsafe { libc::kill(pid, 0) } == -1
                && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
            (own && gone && std::fs::remove_file(entry.path()).is_ok()).then(|| entry.path())
        })
        .collect();
    removed.sort();
    removed
}

/// A copy of a backup for one restore, which holds all private data and is removed on
/// drop, on every exit path of the restore.
struct Scratch {
    /// The copy, in the folder of the repository, of mode 0600.
    path: PathBuf,
}

impl Drop for Scratch {
    /// Remove the copy and each SQLite file beside it.
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        for suffix in ["-journal", "-wal", "-shm"] {
            let mut file = self.path.as_os_str().to_owned();
            file.push(suffix);
            let _ = std::fs::remove_file(file);
        }
    }
}

impl Scratch {
    /// Copy one snapshot of the backup into a new file of mode 0600 in `folder`.
    /// # Arguments
    /// * `source` - The backup file.
    /// * `folder` - The folder of the repository.
    /// # Returns
    /// The copy, which is removed on drop.
    /// # Errors
    /// Gives the failure of the new file or of SQLite, and refuses a backup file that no
    /// mode reads safely. Removes the file after a failure.
    fn copy(source: &Path, folder: &Path) -> Result<Self, StorageError> {
        let path = folder.join(format!(
            ".restore-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |time| time.as_nanos())
        ));
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .map_err(caused(format!(
                "unable to write a copy of the backup in {}",
                folder.display()
            )))?;
        let scratch = Self { path };
        let (source, mode) = super::repository::read_open(source)?;
        snapshot(&source, mode, &scratch.path, &scratch.path)?;
        Ok(scratch)
    }
}

/// Say whether two files are one file, by device and inode.
/// # Arguments
/// * `a` - The first file.
/// * `b` - The second file.
/// # Returns
/// True when both exist and have the same device and inode.
fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(a), Ok(b)) => (a.dev(), a.ino()) == (b.dev(), b.ino()),
        _ => false,
    }
}

/// Give the path of the backup file, and refuse a target that would replace the
/// repository or one of its SQLite files.
/// # Arguments
/// * `repository` - The repository file.
/// * `target` - The backup file, or a folder for a file of the name of the repository.
/// # Returns
/// The backup file, with its folder made absolute.
/// # Errors
/// Refuses a target that is the repository or its `-wal`, `-shm` or `-journal` file,
/// and a folder that cannot be resolved.
fn backup_path(repository: &Path, target: &Path) -> Result<PathBuf, StorageError> {
    let file = if std::fs::metadata(target).is_ok_and(|meta| meta.is_dir()) {
        target.join(
            repository
                .file_name()
                .ok_or(StorageError::state("the repository path has no file name"))?,
        )
    } else {
        target.to_path_buf()
    };
    let name = file
        .file_name()
        .ok_or(StorageError::state(format!(
            "backup {} has no file name",
            file.display()
        )))?
        .to_owned();
    let folder = std::fs::canonicalize(folder_of(&file)).map_err(|error| {
        StorageError::caused(
            format!("the folder of backup {} is unavailable", file.display()),
            error,
        )
    })?;
    let file = folder.join(name);
    let canonical =
        std::fs::canonicalize(repository).map_err(caused("local repository file unavailable"))?;
    let collides = ["", "-wal", "-shm", "-journal"].iter().any(|suffix| {
        let mut own = canonical.as_os_str().to_owned();
        own.push(suffix);
        file == Path::new(&own)
    });
    if collides || same_file(&file, repository) {
        return Err(StorageError::state(format!(
            "backup {} would replace the repository file or one of its SQLite files; name another file",
            file.display()
        )));
    }
    Ok(file)
}

/// Sync a folder, so that a rename or a link in it lasts.
/// # Arguments
/// * `folder` - The folder.
/// # Returns
/// Success once the folder is synced.
/// # Errors
/// Gives the failure of the open or the sync.
fn sync_folder(folder: &Path) -> Result<(), StorageError> {
    std::fs::File::open(folder)
        .and_then(|handle| handle.sync_all())
        .map_err(caused("unable to sync the backup folder"))
}

/// Copy the repository into a backup file.
///
/// The repository passes the open checks of every command first. SQLite then copies
/// one snapshot with `VACUUM INTO` into a new file, which only the owner may read,
/// beside the target. If the process may only read the repository file, SQLite reads
/// it as a read command does. The new file is synced and passes the open checks too. Only then does
/// a hard link publish it under the target name, or a rename with `overwrite`, so the
/// target name never holds a partial or refused backup. With `overwrite`, the full proof
/// of `gos v verify` checks the repository first. So the backup never replaces the last
/// good backup with a file that the proof refuses.
/// # Arguments
/// * `repository` - The repository file.
/// * `target` - The backup file, or a folder for a file of the name of the repository.
/// * `overwrite` - Replace an existing backup file.
/// * `limits` - The admission limits of the open checks.
/// # Returns
/// The backup file, its size and the project code.
/// # Errors
/// Refuses a repository that fails the open checks, a target that exists without
/// `overwrite`, with `overwrite` a repository that the proof of `gos v verify`
/// refuses, a target that would replace the repository, a folder that cannot be
/// written and a path that is not UTF-8. Removes the new file after any failure.
pub(crate) async fn backup(
    repository: &Path,
    target: &Path,
    overwrite: bool,
    limits: AdmissionLimits,
) -> Result<BackupSummary, StorageError> {
    let mut owner = LocalOwnerRepository::open_read_only(repository, limits).await?;
    // A backup over an older one must not replace the last backup that verify accepts
    // with a file that it refuses. A stock change can add no artifact, so the proof runs
    // on each overwrite, and not only after stock arrivals.
    if overwrite {
        owner.verify(limits).await.map_err(|error| {
            StorageError::state(format!(
                "gos v verify refuses the repository ({error}); --overwrite would replace a backup with this file, so name another file"
            ))
        })?;
    }
    drop(owner);
    let file = backup_path(repository, target)?;
    for suffix in ["-wal", "-journal"] {
        let mut log = file.as_os_str().to_owned();
        log.push(suffix);
        if std::fs::symlink_metadata(&log).is_ok() {
            return Err(StorageError::state(format!(
                "backup \"{}\" has the log {} of a SQLite file beside it, which SQLite would apply to the backup; name another file",
                file.display(),
                PathBuf::from(log).display()
            )));
        }
    }
    if !overwrite && std::fs::symlink_metadata(&file).is_ok() {
        return Err(StorageError::state(format!(
            "backup \"{}\" already exists; add --overwrite to replace it",
            file.display()
        )));
    }
    // `read_open` opens the file with the file system, so it runs while this process has
    // no open connection of SQLite to the file. [`snapshot`] gives the reason.
    let (source, mode) = super::repository::read_open(repository)?;
    let repository_id = copy_to(&source, mode, &file, overwrite, Some(limits)).await?;
    let bytes = std::fs::metadata(&file)
        .map_err(caused("backup file unavailable"))?
        .len();
    Ok(BackupSummary {
        file,
        bytes,
        repository_id,
    })
}

/// Copy one snapshot of a database file into a new file, which only the owner may read.
///
/// The copy goes to a new empty file beside `file`, which is synced. With `check`, the
/// copy then passes the open checks of every command. Only then does a hard link, or
/// a rename with `overwrite`, give it its name. The folder is synced last.
/// # Arguments
/// * `repository` - The database file.
/// * `mode` - How SQLite opens the database file.
/// * `file` - The backup file, in a folder that exists.
/// * `overwrite` - Replace an existing file.
/// * `check` - The admission limits of the open checks of the copy, or `None` for no check.
/// # Returns
/// The project code of the copy.
/// # Errors
/// Gives the failure of the new file, of SQLite, of the sync or of the publication,
/// and refuses an existing file without `overwrite`. Removes the new file after any
/// failure.
async fn copy_to(
    repository: &Path,
    mode: super::FileMode,
    file: &Path,
    overwrite: bool,
    check: Option<AdmissionLimits>,
) -> Result<String, StorageError> {
    let folder = folder_of(file);
    let mut temporary_name = std::ffi::OsString::from(".");
    temporary_name.push(file.file_name().unwrap_or_default());
    temporary_name.push(format!(
        ".backup-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |time| time.as_nanos())
    ));
    let temporary = folder.join(temporary_name);
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)
        .map_err(caused(format!("unable to write backup {}", file.display())))?;
    let written = async {
        let repository_id = snapshot(repository, mode, &temporary, file)?;
        if let Some(limits) = check {
            drop(LocalOwnerRepository::open_read_only(&temporary, limits).await?);
        }
        publish(&temporary, file, overwrite)?;
        Ok::<_, StorageError>(repository_id)
    }
    .await;
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    let repository_id = written?;
    sync_folder(&folder)?;
    Ok(repository_id)
}

/// Copy one snapshot of the repository into the new empty file, and sync it.
///
/// The caller chooses the mode. For a file that the process may only read,
/// [`super::repository::read_open`] gives the mode of a read command, so SQLite makes no
/// log beside it. `read_open` opens and closes the file with the file system. A close
/// drops every POSIX lock of the process on the file, those of SQLite included. So the
/// caller calls it only while the process has no open connection of SQLite to the file. A
/// restore copies the repository under its write lock, and passes
/// [`super::FileMode::ReadWrite`] instead.
/// # Arguments
/// * `path` - The repository file.
/// * `mode` - How SQLite opens the repository file.
/// * `temporary` - The new empty file beside the target.
/// * `file` - The backup file, for the messages.
/// # Returns
/// The project code of the copy.
/// # Errors
/// Gives the failure of SQLite or of the sync, and refuses a path that is not UTF-8.
fn snapshot(
    path: &Path,
    mode: super::FileMode,
    temporary: &Path,
    file: &Path,
) -> Result<String, StorageError> {
    let into = temporary.to_str().ok_or(StorageError::state(format!(
        "backup path {} must be UTF-8",
        file.display()
    )))?;
    let source = match mode {
        super::FileMode::ReadWrite => Raw::open(path, ffi::SQLITE_OPEN_READWRITE)?,
        super::FileMode::ReadOnly => Raw::open(path, ffi::SQLITE_OPEN_READONLY)?,
        super::FileMode::Immutable => Raw::open(
            Path::new(&super::immutable_uri(path)),
            ffi::SQLITE_OPEN_READONLY | ffi::SQLITE_OPEN_URI,
        )?,
    };
    source.rows("VACUUM INTO ?1", &[into])?;
    drop(source);
    // A copy can be put back in place of the repository later, by a restore or by hand,
    // and then its path patterns are older than the working files. So each copy holds
    // the restore guard.
    let copy = Raw::open(temporary, ffi::SQLITE_OPEN_READWRITE)?;
    copy.rows(MARK_GUARD, &[GUARD, BACKUP_CAUSE])?;
    let repository_id = copy.project_code()?;
    drop(copy);
    std::fs::OpenOptions::new()
        .write(true)
        .open(temporary)
        .and_then(|handle| handle.sync_all())
        .map_err(caused("unable to sync the backup"))?;
    Ok(repository_id)
}

/// Give the synced copy its name, through a hard link, which refuses an existing file,
/// or through a rename over it with `overwrite`.
/// # Arguments
/// * `temporary` - The synced copy.
/// * `file` - The backup file.
/// * `overwrite` - Replace an existing backup file.
/// # Returns
/// Success once the copy has its name.
/// # Errors
/// Refuses an existing file without `overwrite`, and gives the failure of the link or
/// the rename.
fn publish(temporary: &Path, file: &Path, overwrite: bool) -> Result<(), StorageError> {
    let published = if overwrite {
        std::fs::rename(temporary, file)
    } else {
        std::fs::hard_link(temporary, file).and_then(|()| std::fs::remove_file(temporary))
    };
    match published {
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            Err(StorageError::caused(
                format!(
                    "backup \"{}\" already exists; add --overwrite to replace it",
                    file.display()
                ),
                error,
            ))
        }
        other => other.map_err(caused(format!("unable to write backup {}", file.display()))),
    }
}

/// Write a backup over the repository, through SQLite.
///
/// The backup passes the open checks of every command, and must hold the project code
/// of the repository. The repository needs no Gossil table, so a file that lost them
/// to `fossil rebuild`, or that a command refuses, can be restored. The online backup
/// API of SQLite then writes every page of the backup into the repository in one write
/// transaction, which waits for the writer of another process as every write does.
///
/// A repository file that is missing is made again, unless a `-wal`, `-shm` or
/// `-journal` file of the old file is still there. An existing repository file gets
/// the WAL, and the restore takes its write lock. Under that lock it first copies the
/// file beside itself, under the name from [`before_restore`], so a restore of the
/// wrong backup loses nothing. The lock keeps each commit of another process out of
/// the gap between that copy and the restore. The restored repository then passes the
/// open checks.
///
/// A restore keeps the lock state of the repository, whatever the state of the backup,
/// so a locked server stays locked. For that, the pages come from a copy of the backup,
/// of mode 0600, in the folder of the repository. Before the pages are copied, that
/// copy gets the lock state of the repository. The state is read from the copy from
/// before the restore, under the write lock, so the one write of the restore keeps the
/// lock. A missing repository file takes the state of the backup.
///
/// Before it copies the backup, the restore removes each copy of a backup that a
/// restore which stopped left in the folder of the repository, as
/// [`remove_stale_copies`] proves. When the repository file lies in the folder of a
/// checkout of the restored repository, the summary names that folder, so that the
/// command can warn that the copy from before the restore lies there too.
///
/// The restore can go back to an older list of path patterns, so a working file that was
/// private can look like code. So the restore writes the restore guard, the config row
/// `gossil-restore-guard`, into the copy of the backup before it copies the pages, and the
/// guard holds in the one write of the restore. While it stands, Gossil writes nothing
/// public. Each restore writes it, also a restore to a missing SQLite file.
///
/// The restored SQLite file keeps the config row `gossil-purge-unwiped` of an
/// unfinished wipe of a purge, from the backup or from the SQLite file that the restore
/// replaces. The write-ahead log of that SQLite file can still hold purged bytes. A
/// restore over an existing SQLite file gives the row a new value, so a wipe that read
/// the row before the restore does not delete it. The summary says whether the row is
/// there, so that the command can try the wipe.
/// # Arguments
/// * `source` - The backup file.
/// * `repository` - The repository file.
/// * `limits` - The admission limits of the open checks.
/// # Returns
/// The project code, the checkouts that the backup lacks and the copy from before the
/// restore. It also gives the lock against stock Fossil of the backup and of the
/// restored repository, the stale copies that it removed and the checkout folder that
/// holds the repository file. It also says whether the restored SQLite file holds the row of
/// an unfinished wipe, and the restore guard.
/// # Errors
/// Refuses a backup that fails the open checks, a backup of another repository, a
/// repository file that the process may only read, a `-wal`, `-shm` or `-journal`
/// file beside it that the process may only read, a repository file that SQLite
/// cannot read and a leftover SQLite file beside a missing repository. Gives the failure of SQLite, such as a lock held past the busy timeout.
pub(crate) async fn restore(
    source: &Path,
    repository: &Path,
    limits: AdmissionLimits,
) -> Result<RestoreSummary, StorageError> {
    // The checks of the backup file give the messages that name it.
    drop(LocalOwnerRepository::open_read_only(source, limits).await?);
    let prepared = Prepared::copy(source, &folder_of(repository), limits).await?;
    finish(prepared, source, repository, limits).await
}

/// The private copy of a backup for one restore, and what the checks of that copy read.
///
/// The restore reads the project code, the checkouts and the lock state from the copy,
/// and not from the backup file again. So a backup file that another process replaces
/// after the copy cannot reach the restore.
struct Prepared {
    /// The copy, removed on drop.
    scratch: Scratch,
    /// The project code of the copy.
    repository_id: String,
    /// The checkouts that the copy registers.
    kept: BTreeSet<String>,
    /// The folder of each checkout that the copy registers.
    roots: Vec<PathBuf>,
    /// Whether the copy is locked against stock Fossil.
    backup_locked: bool,
    /// The copies of earlier restores that stopped, which the restore removed.
    removed: Vec<PathBuf>,
    /// Whether the copy holds the row of an unfinished wipe of a purge.
    unwiped: bool,
}

impl Prepared {
    /// Copy the backup into the folder of the repository, then check the copy.
    /// # Arguments
    /// * `source` - The backup file.
    /// * `folder` - The folder of the repository.
    /// * `limits` - The admission limits of the open checks.
    /// # Returns
    /// The checked copy and its facts.
    /// # Errors
    /// Gives the failure of the copy, and refuses a copy that fails the open checks.
    /// The copy is removed after any failure.
    async fn copy(
        source: &Path,
        folder: &Path,
        limits: AdmissionLimits,
    ) -> Result<Self, StorageError> {
        let removed = remove_stale_copies(folder);
        let scratch = Scratch::copy(source, folder)?;
        drop(LocalOwnerRepository::open_read_only(&scratch.path, limits).await?);
        let backup = Raw::open(&scratch.path, ffi::SQLITE_OPEN_READONLY)?;
        let repository_id = backup.project_code()?;
        let kept = backup.checkouts();
        let roots = backup.roots();
        let backup_locked = backup.locked()?;
        let unwiped = !backup.rows(UNWIPED_ROW, &[UNWIPED])?.is_empty();
        drop(backup);
        Ok(Self {
            scratch,
            repository_id,
            kept,
            roots,
            backup_locked,
            removed,
            unwiped,
        })
    }
}

/// Write a checked copy of a backup over the repository, as [`restore`] describes.
/// # Arguments
/// * `prepared` - The checked copy of the backup.
/// * `source` - The backup file, which must not be the repository.
/// * `repository` - The repository file.
/// * `limits` - The admission limits of the open checks.
/// # Returns
/// What the restore wrote.
/// # Errors
/// As [`restore`].
async fn finish(
    prepared: Prepared,
    source: &Path,
    repository: &Path,
    limits: AdmissionLimits,
) -> Result<RestoreSummary, StorageError> {
    finish_with(prepared, source, repository, limits, || {}).await
}

/// Write a checked copy of a backup over the repository, as [`finish`] does, and run
/// `inside` under the write lock.
///
/// `inside` runs after the restore keeps its copy of the repository from before the
/// restore, and before it writes the pages of the backup. A test runs another process
/// there.
/// # Arguments
/// * `prepared` - The checked copy of the backup.
/// * `source` - The backup file, which must not be the repository.
/// * `repository` - The repository file.
/// * `limits` - The admission limits of the open checks.
/// * `inside` - Runs once in that window under the write lock, and only when the
///   repository exists.
/// # Returns
/// What the restore wrote.
/// # Errors
/// As [`restore`].
async fn finish_with(
    prepared: Prepared,
    source: &Path,
    repository: &Path,
    limits: AdmissionLimits,
    inside: impl FnOnce(),
) -> Result<RestoreSummary, StorageError> {
    let Prepared {
        scratch,
        repository_id,
        kept,
        roots,
        backup_locked,
        removed,
        mut unwiped,
    } = prepared;
    let missing = match std::fs::symlink_metadata(repository) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
        other => other
            .map(|_| false)
            .map_err(caused("local repository file unavailable"))?,
    };
    if !missing && same_file(source, repository) {
        return Err(StorageError::state(
            "the backup is the repository file; name the backup that gos v backup wrote",
        ));
    }
    if !missing {
        // SQLite would open a file that the process may only read in read-only mode,
        // and make a log beside it that blocks the next writer.
        super::repository::write_open(repository)?;
    }
    if missing {
        for suffix in ["-wal", "-shm", "-journal"] {
            let mut leftover = repository.as_os_str().to_owned();
            leftover.push(suffix);
            if std::fs::symlink_metadata(&leftover).is_ok() {
                return Err(StorageError::state(format!(
                    "the repository file {} is missing, and {} of the old file is still there; move it aside, then restore again",
                    repository.display(),
                    Path::new(&leftover).display()
                )));
            }
        }
    }
    let flags = if missing {
        ffi::SQLITE_OPEN_READWRITE | ffi::SQLITE_OPEN_CREATE
    } else {
        ffi::SQLITE_OPEN_READWRITE
    };
    let target = Raw::open(repository, flags)?;
    let (mut lost, mut keep, mut locked) = (BTreeSet::new(), None, backup_locked);
    if !missing {
        let found = target.project_code().map_err(|error| {
            unless_locked(error, |error| format!(
                "SQLite cannot read the repository file {} as a Fossil repository ({error}); move it aside with each of its -wal, -shm and -journal files, then restore again",
                repository.display()
            ))
        })?;
        if found != repository_id {
            return Err(StorageError::state(format!(
                "the backup is of repository {repository_id}, and {} is repository {found}; name a backup of this repository",
                repository.display()
            )));
        }
        // A stock clone holds the project code of the repository, but no Gossil table
        // and no private artifact. A restore would write the private data into it.
        let rows = target.rows(GOSSIL_FILE, &[])?;
        let clone = rows.is_empty();
        if clone {
            return Err(StorageError::state(format!(
                "{} has no Gossil table and no private artifact, so it may be a stock Fossil clone, which must not receive private data; if it is the repository, move it aside with each of its -wal, -shm and -journal files, then restore again",
                repository.display()
            )));
        }
        lost = target.checkouts();
    }
    if !missing {
        // The copy of the repository from before the restore and the restore form one
        // critical section: the write lock is held from before the copy to the end of
        // the restore, so no commit of another process falls between them. The WAL
        // lets that copy read the repository while the lock is held.
        target.rows("PRAGMA journal_mode=WAL", &[])?;
    }
    // The copy of the backup holds all private data. Its guard removes it on every
    // exit path.
    let backup = Raw::open(&scratch.path, ffi::SQLITE_OPEN_READWRITE)?;
    let pages = Pages::new(&backup, &target)?;
    if !missing {
        pages.lock()?;
        let before = before_restore(repository).await.map_err(|error| {
            unless_locked(error, |error| format!(
                "unable to keep a copy of the repository file {} before the restore ({error}); move it aside with each of its -wal, -shm and -journal files, then restore again",
                repository.display()
            ))
        })?;
        // The copy from before the restore was made under the write lock, so its lock
        // state is that of the repository at the restore.
        let old = Raw::open(&before, ffi::SQLITE_OPEN_READONLY)?;
        locked = old.locked()?;
        // The WAL of a purge whose wipe is unfinished can still hold purged bytes after
        // the restore, so the restored SQLite file keeps the row, and the next write wipes.
        let old_unwiped = !old.rows(UNWIPED_ROW, &[UNWIPED])?.is_empty();
        drop(old);
        keep = Some(before);
        if locked != backup_locked {
            // A step releases the lock of the source before it returns, and a change
            // of the source through the connection of the copy updates the copy.
            backup.rows(if locked { FOSSIL_LOCK } else { FOSSIL_UNLOCK }, &[])?;
        }
        if old_unwiped || unwiped {
            // A new value, so a wipe that read the row before the restore does not
            // delete the row after it.
            backup.rows(MARK_UNWIPED, &[UNWIPED])?;
            unwiped = true;
        }
        inside();
    }
    // The restore can go back to an older list of path patterns, so a working file that
    // was private can look like code. The guard keeps every public write out until the
    // user checks. It goes into the copy of the backup, so it holds in the one write of
    // the restore. Each restore writes it, also to a missing file: the folders of the
    // working copies of the old file can still hold their working files.
    backup.rows(MARK_GUARD, &[GUARD, RESTORE_CAUSE])?;
    pages.copy()?;
    drop(target);
    drop(backup);
    drop(LocalOwnerRepository::open_read_only(repository, limits).await?);
    // A checkout whose folder holds the repository file holds the copy from before the
    // restore too. Add skips such a copy by its name, but the restore says so.
    let file = std::fs::canonicalize(repository).unwrap_or_else(|_| repository.to_path_buf());
    let inside_checkout = roots.into_iter().find(|root| file.starts_with(root));
    Ok(RestoreSummary {
        repository_id,
        lost_checkouts: lost.difference(&kept).cloned().collect(),
        kept: keep,
        locked,
        backup_locked,
        removed,
        inside_checkout,
        unwiped,
    })
}

/// Find the config row of an unfinished wipe of a purge.
const UNWIPED_ROW: &str = "SELECT name FROM config WHERE name=?1";

/// Copy the repository file as it is before a restore, beside it.
///
/// The copy is named after the repository, with `.before-restore-` and the UTC time
/// of the restore to the second, such as `work.gossil.before-restore-20261207T101500Z`.
/// A later restore in the same second adds a counter, such as `-2`.
/// # Arguments
/// * `repository` - The repository file, which the process may write. SQLite opens
///   it for reading and writing, so the copy keeps the locks of the restore.
/// # Returns
/// The copy.
/// # Errors
/// Gives the failure of the copy, and refuses the restore when 10,000 copies already
/// have the name of this second.
async fn before_restore(repository: &Path) -> Result<PathBuf, StorageError> {
    let mut name = repository
        .file_name()
        .ok_or(StorageError::state("the repository path has no file name"))?
        .to_owned();
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_secs());
    let now = chrono::DateTime::from_timestamp(i64::try_from(seconds).unwrap_or(0), 0)
        .unwrap_or_default();
    name.push(now.format(".before-restore-%Y%m%dT%H%M%SZ").to_string());
    // A second restore in the same second takes the next free counter, such as `-2`.
    // The restore holds the write lock of the repository, so no other restore of it
    // takes the name between the check and the copy.
    let mut file = repository.with_file_name(&name);
    let mut counter = 1_u32;
    while std::fs::symlink_metadata(&file).is_ok() {
        counter = counter
            .checked_add(1)
            .filter(|counter| *counter <= 10_000)
            .ok_or(StorageError::state(
                "10,000 copies from before a restore already have the name of this second",
            ))?;
        let mut next = name.clone();
        next.push(format!("-{counter}"));
        file = repository.with_file_name(next);
    }
    // The restore holds its connection of SQLite to the repository, and has proved that
    // the process may write the file. So the copy does not open the file with the file
    // system.
    copy_to(repository, super::FileMode::ReadWrite, &file, false, None).await?;
    Ok(file)
}

/// A copy of every page of one database into another, through the online backup API.
///
/// The copy takes the write lock of the target at [`Pages::lock`], or at the start of
/// [`Pages::copy`], and holds it until the copy ends. Drop finishes the copy, which
/// releases the lock and leaves the target as it was when no page was written.
struct Pages<'a> {
    /// The backup object of SQLite.
    backup: *mut ffi::sqlite3_backup,
    /// The target, for its errors.
    target: &'a Raw,
}

impl<'a> Pages<'a> {
    /// Start a copy of `source` into `target`.
    /// # Arguments
    /// * `source` - The backup.
    /// * `target` - The repository.
    /// # Returns
    /// The copy, which has taken no lock yet.
    /// # Errors
    /// Gives the failure of SQLite.
    fn new(source: &'a Raw, target: &'a Raw) -> Result<Self, StorageError> {
        let main = c"main";
        // SAFETY: both handles are open, and the names are NUL-terminated.
        let backup =
            unsafe { ffi::sqlite3_backup_init(target.db, main.as_ptr(), source.db, main.as_ptr()) };
        // SAFETY: the handle is open.
        let failure = target.error(unsafe { ffi::sqlite3_errcode(target.db) });
        // A null object, when SQLite refuses the copy, is finished as a no-op on drop.
        (!backup.is_null())
            .then_some(Self { backup, target })
            .ok_or(failure)
    }

    /// Run one step of `pages` pages, or of every page for `-1`. The busy timeout of the
    /// target waits for a lock that another process holds.
    /// # Arguments
    /// * `pages` - The pages of the step.
    /// # Returns
    /// The result code of the step.
    fn step(&self, pages: c_int) -> c_int {
        // SAFETY: the backup object is live until drop.
        unsafe { ffi::sqlite3_backup_step(self.backup, pages) }
    }

    /// Take the write lock of the target and copy no page yet, so no other process
    /// commits to the target until the copy ends. Other processes may still read it.
    /// # Returns
    /// Success once the lock is held.
    /// # Errors
    /// Gives the failure of SQLite, named by the result code of the step. A lock that
    /// stays held for the busy timeout gives `database is locked`.
    fn lock(&self) -> Result<(), StorageError> {
        let code = self.step(0);
        (code == ffi::SQLITE_OK)
            .then_some(())
            .ok_or(self.target.error(code))
    }

    /// Copy every page and finish.
    /// # Returns
    /// Success once every page is in the target.
    /// # Errors
    /// Gives the failure of SQLite, named by the result code of the step or of the
    /// finish. A lock that stays held for the busy timeout gives `database is locked`,
    /// and a log that the process may only read gives
    /// `attempt to write a readonly database`. A restore refuses such a log by name
    /// before it copies, so this failure needs a log that turns read-only during the copy.
    fn copy(self) -> Result<(), StorageError> {
        let code = self.step(-1);
        let backup = self.backup;
        let target = self.target;
        std::mem::forget(self);
        // SAFETY: the backup object is finished once, here, as drop is skipped.
        let finished = unsafe { ffi::sqlite3_backup_finish(backup) };
        let code = Some(code)
            .filter(|code| *code != ffi::SQLITE_DONE)
            .unwrap_or(finished);
        (code == ffi::SQLITE_OK)
            .then_some(())
            .ok_or(target.error(code))
    }
}

impl Drop for Pages<'_> {
    fn drop(&mut self) {
        // SAFETY: the backup object is finished once, here.
        unsafe { ffi::sqlite3_backup_finish(self.backup) };
    }
}

#[cfg(test)]
/// Check the target rules of a backup without SQLite.
mod tests {
    use super::*;

    /// A target that names the repository or one of its SQLite files is refused,
    /// and a folder gets a file of the name of the repository.
    /// # Panics
    /// Panics if a colliding target is accepted, or the folder rule differs.
    #[test]
    fn a_backup_never_replaces_the_repository() {
        let temp = tempfile::tempdir().unwrap();
        let repository = temp.path().join("r.gossil");
        std::fs::write(&repository, b"x").unwrap();
        for name in [
            "r.gossil",
            "r.gossil-wal",
            "r.gossil-shm",
            "r.gossil-journal",
        ] {
            let error = backup_path(&repository, &temp.path().join(name)).unwrap_err();
            assert!(error.operation.contains("would replace"), "{name}");
        }
        let link = temp.path().join("link.gossil");
        std::fs::hard_link(&repository, &link).unwrap();
        assert!(backup_path(&repository, &link).is_err());
        let canonical = std::fs::canonicalize(temp.path()).unwrap();
        let folder = temp.path().join("saved");
        std::fs::create_dir(&folder).unwrap();
        assert_eq!(
            backup_path(&repository, &folder).unwrap(),
            canonical.join("saved").join("r.gossil")
        );
        assert_eq!(
            backup_path(&repository, &temp.path().join("b.gossil")).unwrap(),
            canonical.join("b.gossil")
        );
        assert!(backup_path(&repository, &temp.path().join("missing/b.gossil")).is_err());
        let error = backup_path(&repository, &temp.path().join("missing/..")).unwrap_err();
        assert!(error.operation.contains("has no file name"));
        assert!(backup_path(Path::new("/"), temp.path()).is_err());
        let gone = temp.path().join("gone.gossil");
        let error = backup_path(&gone, &temp.path().join("b.gossil")).unwrap_err();
        assert_eq!(error.operation, "local repository file unavailable");
        let here = std::fs::canonicalize(".").unwrap();
        assert_eq!(
            backup_path(&repository, Path::new("relative.gossil")).unwrap(),
            here.join("relative.gossil")
        );
    }

    /// The raw connection refuses a path with NUL and a missing file, gives the
    /// failure of a bad bind, and refuses a file with no project code.
    /// # Panics
    /// Panics if one of these succeeds.
    #[test]
    fn the_raw_connection_gives_each_failure() {
        libsql_first();
        let temp = tempfile::tempdir().unwrap();
        let nul = Raw::open(Path::new("a\0b"), ffi::SQLITE_OPEN_READONLY);
        assert_eq!(nul.err().unwrap().operation, "invalid local database path");
        let missing = Raw::open(&temp.path().join("none"), ffi::SQLITE_OPEN_READONLY);
        let error = missing.err().unwrap();
        assert!(
            error.to_string().contains("unable to open database file"),
            "{error}"
        );
        let file = temp.path().join("empty.db");
        let raw = Raw::open(&file, ffi::SQLITE_OPEN_READWRITE | ffi::SQLITE_OPEN_CREATE).unwrap();
        assert!(raw.rows("SELECT ?1", &["a", "b"]).is_err());
        raw.rows("CREATE TABLE config(name, value)", &[]).unwrap();
        let error = raw.project_code().unwrap_err();
        assert_eq!(error.operation, "the file has no project code");
        assert!(raw.checkouts().is_empty());
    }

    /// A publication refuses an existing name without overwrite, and gives the failure
    /// of a rename. A sync of a missing folder fails.
    /// # Panics
    /// Panics if one of these succeeds.
    #[test]
    fn a_publication_gives_each_failure() {
        let temp = tempfile::tempdir().unwrap();
        let (copy, file) = (temp.path().join("copy"), temp.path().join("file"));
        std::fs::write(&copy, b"copy").unwrap();
        std::fs::write(&file, b"old").unwrap();
        let error = publish(&copy, &file, false).unwrap_err();
        assert!(
            error
                .operation
                .ends_with("already exists; add --overwrite to replace it")
        );
        let error = publish(&temp.path().join("none"), &file, true).unwrap_err();
        assert!(error.operation.starts_with("unable to write backup "));
        assert_eq!(std::fs::read(&file).unwrap(), b"old");
        let error = sync_folder(&temp.path().join("none")).unwrap_err();
        assert_eq!(error.operation, "unable to sync the backup folder");
    }

    /// Let libsql set up SQLite before a raw connection does. libsql refuses to set up
    /// SQLite once another connection of the process has started it, so a test that
    /// opens a raw connection first would break each later libsql test of the process.
    fn libsql_first() {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(async {
                drop(
                    libsql::Builder::new_local(":memory:")
                        .build()
                        .await
                        .unwrap(),
                );
            });
    }

    /// Make a repository with no checkout.
    /// # Arguments
    /// * `path` - The new repository file.
    /// * `id` - Its project code.
    /// # Returns
    /// The admission limits of the fixture.
    async fn repository(path: &Path, id: &str) -> AdmissionLimits {
        let limits = crate::vcs_open::limits();
        drop(
            LocalOwnerRepository::initialize(
                path,
                crate::storage::InitializeOptions {
                    repository_id: id,
                    owner_id: "owner",
                    date: "2026-12-08 10:00:00",
                    user: b"owner",
                    password: "secret",
                    sha1: false,
                    content_limits: limits.content,
                    parse_limits: limits.parser,
                },
            )
            .await
            .unwrap(),
        );
        limits
    }

    /// Lock or unlock a repository against stock Fossil.
    /// # Arguments
    /// * `path` - The repository file.
    /// * `state` - The new state.
    async fn set(path: &Path, state: crate::storage::FossilLock) {
        let limits = crate::vcs_open::limits();
        let mut owner = LocalOwnerRepository::open(path, limits).await.unwrap();
        owner.set_fossil_lock(state, limits).await.unwrap();
    }

    /// A backup file that another process replaces after the restore copied it cannot
    /// reach the restore: neither a backup of another repository, nor an unlocked backup
    /// in place of a locked one over a locked repository. The restore writes the checked
    /// copy, keeps the project and the lock, and leaves no copy of the backup.
    /// # Panics
    /// Panics if the restore writes the replaced file, or a lock or a copy is wrong.
    #[test]
    fn a_backup_replaced_after_the_copy_cannot_reach_the_restore() {
        use crate::storage::FossilLock::{Locked, Unlocked};
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let temp = tempfile::tempdir().unwrap();
            let dir = temp.path();
            let (live, source) = (dir.join("live.gossil"), dir.join("source.gossil"));
            let (ours, theirs) = (
                "0123456789abcdef0123456789abcdef01234567",
                "89abcdef0123456789abcdef0123456789abcdef",
            );
            let limits = repository(&live, ours).await;
            repository(&dir.join("other.gossil"), theirs).await;
            backup(&live, &dir.join("unlocked.gossil"), false, limits)
                .await
                .unwrap();
            set(&live, Locked).await;
            let files = |dir: &Path| {
                let mut names: Vec<String> = std::fs::read_dir(dir)
                    .unwrap()
                    .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                    .filter(|name| !name.starts_with("live.gossil"))
                    .collect();
                names.sort();
                names
            };
            for swapped in ["other.gossil", "unlocked.gossil"] {
                backup(&live, &source, true, limits).await.unwrap();
                let prepared = Prepared::copy(&source, dir, limits).await.unwrap();
                let names = files(dir);
                std::fs::copy(dir.join(swapped), &source).unwrap();
                let summary = finish(prepared, &source, &live, limits).await.unwrap();
                assert_eq!(summary.repository_id, ours, "{swapped}");
                assert!(summary.locked && summary.backup_locked, "{swapped}");
                let file = Raw::open(&live, ffi::SQLITE_OPEN_READONLY).unwrap();
                assert_eq!(file.project_code().unwrap(), ours, "{swapped}");
                assert!(file.locked().unwrap(), "{swapped}");
                drop(file);
                let kept = summary.kept.unwrap();
                std::fs::remove_file(&kept).unwrap();
                let mut left = files(dir);
                left.retain(|name| !name.starts_with(".restore-"));
                assert_eq!(files(dir), left, "a copy of the backup stays");
                assert_eq!(names.len() - 1, left.len(), "{swapped}");
            }
            set(&live, Unlocked).await;
        });
    }

    /// The copy of a backup for a restore holds all private data, so only its owner may
    /// read it, and its guard removes it. A copy that fails leaves no file.
    /// # Panics
    /// Panics if the mode differs, or a file stays.
    #[test]
    fn the_copy_for_a_restore_is_private_and_removed() {
        use std::os::unix::fs::PermissionsExt;
        libsql_first();
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("b.gossil");
        let raw = Raw::open(
            &source,
            ffi::SQLITE_OPEN_READWRITE | ffi::SQLITE_OPEN_CREATE,
        )
        .unwrap();
        raw.rows("CREATE TABLE config(name PRIMARY KEY, value, mtime)", &[])
            .unwrap();
        raw.rows("INSERT INTO config VALUES('project-code','abc',0)", &[])
            .unwrap();
        drop(raw);
        let folder = temp.path().join("work");
        std::fs::create_dir(&folder).unwrap();
        let scratch = Scratch::copy(&source, &folder).unwrap();
        let mode = std::fs::metadata(&scratch.path)
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        let path = scratch.path.clone();
        drop(scratch);
        assert!(!path.exists());
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
        // A source with no project code fails after the file is made.
        std::fs::write(temp.path().join("empty.db"), b"").unwrap();
        assert!(Scratch::copy(&temp.path().join("empty.db"), &folder).is_err());
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
        assert!(Scratch::copy(&source, &temp.path().join("none")).is_err());
    }

    /// The environment variable that names the action of [`restore_child`], which is
    /// `read` or `write`.
    const CHILD_ACTION: &str = "GOSSIL_RESTORE_CHILD_ACTION";
    /// The environment variable that names the repository of [`restore_child`].
    const CHILD_FILE: &str = "GOSSIL_RESTORE_CHILD_FILE";

    /// Run [`restore_child`] in a new process of this test binary, as another program
    /// beside a restore. A POSIX lock belongs to a process, so only another process
    /// sees the locks that the restore holds in the kernel.
    /// # Arguments
    /// * `action` - `read`, which opens the repository, reads a row and closes it, or
    ///   `write`, which commits one config row with a busy timeout of 300 ms.
    /// * `file` - The repository.
    /// # Returns
    /// The last line of the child, which is `ok` or the failure of SQLite.
    fn child(action: &str, file: &Path) -> String {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "storage::backup::tests::restore_child",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(CHILD_ACTION, action)
            .env(CHILD_FILE, file)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout);
        // The harness prints the name of the test on the same line, before the result.
        let (_, result) = text.rsplit_once("CHILD: ").unwrap_or_default();
        result.lines().next().unwrap_or_default().to_owned()
    }

    /// The other process of [`a_restore_keeps_its_locks_while_it_copies_the_repository`].
    /// When the test binary runs it as a test of its own, with no variables, it changes
    /// no file and prints the failure of its write.
    #[test]
    #[ignore = "runs only as the child process of another test"]
    fn restore_child() {
        // With no variables, as when the harness runs the ignored tests, the child opens
        // the private temporary database of SQLite. That database has no table `config`,
        // so the child prints the failure of the write.
        let action = std::env::var(CHILD_ACTION).unwrap_or_default();
        let file = std::env::var(CHILD_FILE).unwrap_or_default();
        let raw = Raw::open(Path::new(&file), ffi::SQLITE_OPEN_READWRITE).unwrap();
        let statements: &[&str] = if action == "read" {
            &["SELECT count(*) FROM config"]
        } else {
            // SAFETY: the handle is open.
            unsafe { ffi::sqlite3_busy_timeout(raw.db, 300) };
            &[
                "BEGIN IMMEDIATE",
                "INSERT INTO config(name, value, mtime) VALUES('restore-child', 'x', 0)",
                "COMMIT",
            ]
        };
        let result = statements
            .iter()
            .try_for_each(|sql| raw.rows(sql, &[]).map(drop));
        drop(raw);
        let text = result.map_or_else(|error| error.to_string(), |()| "ok".to_owned());
        println!("CHILD: {text}");
    }

    /// A restore holds the locks of SQLite on the repository from the start of the copy
    /// that it keeps to the end of the restore. Another process may close the repository
    /// inside that window. Its connection must not be the last one then, because the last
    /// connection moves the log into the file and deletes the log and its index. So a write
    /// of another process waits for the restore, and never goes into a log that the
    /// restore discards. No write that succeeds is lost.
    /// # Panics
    /// Panics if the write of the other process succeeds inside the window, or the
    /// restore fails.
    #[test]
    fn a_restore_keeps_its_locks_while_it_copies_the_repository() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let temp = tempfile::tempdir().unwrap();
            let dir = temp.path();
            let (live, source) = (dir.join("live.gossil"), dir.join("source.gossil"));
            let limits = repository(&live, "0123456789abcdef0123456789abcdef01234567").await;
            backup(&live, &source, false, limits).await.unwrap();
            let prepared = Prepared::copy(&source, dir, limits).await.unwrap();
            let mut seen = None;
            let summary = finish_with(prepared, &source, &live, limits, || {
                // The first child closes as if it were the last connection. The second
                // tries a write in the window.
                let read = child("read", &live);
                seen = Some((read, child("write", &live)));
            })
            .await;
            let (read, write) = seen.unwrap();
            assert_eq!(read, "ok");
            let kept = summary.unwrap().kept.unwrap();
            let has_row = |file: &Path| {
                let raw = Raw::open(file, ffi::SQLITE_OPEN_READONLY).unwrap();
                !raw.rows(UNWIPED_ROW, &["restore-child"])
                    .unwrap()
                    .is_empty()
            };
            // Before the fix the write succeeded in a new log, and the restore then
            // discarded it, so it was in neither file.
            assert!(
                write.contains("database is locked"),
                "a write beside the restore was not refused, and is lost: {write}"
            );
            assert!(!has_row(&kept) && !has_row(&live));
        });
    }

    /// A restore over a SQLite file writes the restore guard, and each restore gives it a
    /// new value. A clear keeps a guard that a restore wrote again after the check read
    /// it, and a clear with no guard leaves none. A backup holds a guard, and a restore to
    /// a missing SQLite file writes one.
    /// # Panics
    /// Panics if a guard is missing, kept or cleared against these rules.
    #[test]
    fn a_restore_writes_the_guard_and_a_clear_keeps_a_newer_one() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let temp = tempfile::tempdir().unwrap();
            let dir = temp.path();
            let (live, source) = (dir.join("live.gossil"), dir.join("source.gossil"));
            let limits = repository(&live, "0123456789abcdef0123456789abcdef01234567").await;
            backup(&live, &source, false, limits).await.unwrap();
            restore(&source, &live, limits).await.unwrap();
            let token = |live: PathBuf| async move {
                let mut owner = LocalOwnerRepository::open(&live, limits).await.unwrap();
                owner.restore_guard().await.unwrap()
            };
            let first = token(live.clone()).await.unwrap();
            assert_eq!(crate::storage::guard_cause(&first), RESTORE_CAUSE);
            restore(&source, &live, limits).await.unwrap();
            let second = token(live.clone()).await.unwrap();
            assert_ne!(first, second);
            let mut owner = LocalOwnerRepository::open(&live, limits).await.unwrap();
            assert!(!owner.clear_restore_guard(&first, limits).await.unwrap());
            assert_eq!(owner.restore_guard().await.unwrap(), Some(second.clone()));
            assert!(owner.clear_restore_guard(&second, limits).await.unwrap());
            assert_eq!(owner.restore_guard().await.unwrap(), None);
            assert!(owner.clear_restore_guard(&second, limits).await.unwrap());
            drop(owner);
            for file in std::fs::read_dir(dir).unwrap() {
                let file = file.unwrap().path();
                if file.to_string_lossy().contains("live.gossil") {
                    std::fs::remove_file(file).unwrap();
                }
            }
            // A backup holds the guard of a backup, and a restore to a missing file
            // writes its own.
            let mut copy = LocalOwnerRepository::open(&source, limits).await.unwrap();
            let held = copy.restore_guard().await.unwrap().unwrap();
            assert_eq!(crate::storage::guard_cause(&held), BACKUP_CAUSE);
            drop(copy);
            let summary = restore(&source, &live, limits).await.unwrap();
            assert!(summary.kept.is_none());
            let third = token(live.clone()).await.unwrap();
            assert_eq!(crate::storage::guard_cause(&third), RESTORE_CAUSE);
        });
    }

    /// The cause of a guard comes from its token, and a value that no Gossil command
    /// wrote counts as a restore.
    #[test]
    fn the_cause_of_a_guard_comes_from_its_token() {
        let text = |value: &str| format!("text:{}", crate::content_hash::hex(value.as_bytes()));
        assert_eq!(crate::storage::guard_cause(&text("open 2026 ab")), "open");
        assert_eq!(
            crate::storage::guard_cause(&text("open 2026 ab").to_ascii_uppercase()),
            "open"
        );
        assert_eq!(
            crate::storage::guard_cause(&text("restore 2026 ab")),
            "restore"
        );
        assert_eq!(
            crate::storage::guard_cause(&text("backup 2026 ab")),
            "backup"
        );
        assert_eq!(crate::storage::guard_cause("blob:6F70656E20"), "restore");
        assert_eq!(crate::storage::guard_cause(""), "restore");
    }

    /// A folder that cannot be read gives no stale copy to remove.
    #[test]
    fn a_missing_folder_has_no_stale_copy() {
        let temp = tempfile::tempdir().unwrap();
        assert!(remove_stale_copies(&temp.path().join("none")).is_empty());
    }
}
