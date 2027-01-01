//! Bound complete regular-file captures to the registered checkout descriptor.
//!
//! ## Recommendations
//! Capture and recheck the complete explicit batch before publishing native tracking rows.
use super::{StorageError, TrackingLimits};
use std::{
    ffi::CString, fs::File, os::fd::AsRawFd, os::unix::ffi::OsStrExt, os::unix::fs::MetadataExt,
    path::Path,
};
pub(in crate::storage::repository) mod outside;
mod unix;
pub(in crate::storage::repository) mod write;
use unix::Facts;
pub(in crate::storage::repository) use unix::OpenedRoot;

/// A capture holds exact bytes, native facts and parent descriptors until [`Captured::observed`].
pub(in crate::storage::repository) struct Captured {
    /// Working bytes used only for bounded in-transaction stability checks.
    pub(in crate::storage::repository) bytes: Vec<u8>,
    /// Native executable flag for the new tracking row.
    pub(in crate::storage::repository) mode: i64,
    /// Modification time observed during initial enrollment.
    pub(in crate::storage::repository) mtime: i64,
    /// Descriptor identity and timestamps compared by the final recheck.
    facts: Facts,
    /// Original directory descriptors and edges, retained until the capture is observed.
    parent: unix::Parent,
}

/// An observed capture keeps the facts of one capture after a command has used its bytes.
///
/// It holds the facts of the leaf and of each directory on its path, with no bytes and
/// no open descriptor. So a command that captures many files holds the bytes of one
/// file at a time.
#[derive(Clone)]
pub(in crate::storage::repository) struct Observed {
    /// Descriptor identity and timestamps of the leaf, compared by the final recheck.
    facts: Facts,
    /// The identity of each directory below the root on the path, in order.
    edges: Vec<Facts>,
}

impl Captured {
    /// Give the inode and the change time of the file that the capture read.
    /// # Returns
    /// The identity, or `None` when the change time does not fit.
    pub(in crate::storage::repository) fn identity(
        &self,
    ) -> Option<crate::storage::repository::signature::Identity> {
        self.facts.identity()
    }
    /// Drop the bytes and the descriptors, and keep the facts for the final recheck.
    /// # Returns
    /// The facts of the leaf and of each directory on its path.
    pub(in crate::storage::repository) fn observed(self) -> Observed {
        Observed {
            edges: self.parent.identities(),
            facts: self.facts,
        }
    }

    /// Drop the bytes and the descriptors, and keep the facts as those of an
    /// observation, as [`Pass::observe`] gives them.
    /// # Returns
    /// The size, time, mode and identity of the file that the capture read, and the
    /// facts for the final recheck.
    pub(in crate::storage::repository) fn into_stat(self) -> Stat {
        Stat {
            size: self.facts.size,
            mtime: self.mtime,
            mode: self.mode,
            identity: self.facts.identity(),
            observed: self.observed(),
        }
    }
}

/// Refuse path reinterpretation, platform aliases and internal locator paths.
/// # Arguments
/// * `path` - Exact relative UTF-8 tracking pathname to validate.
/// * `limits` - Nonzero structural bounds and pathname ceilings.
/// # Returns
/// Success when the path has the supported spelling and fits the bounds.
/// # Errors
/// Refuses zero structural bounds, invalid or reserved paths and unqualified non-ASCII paths on macOS.
pub(in crate::storage::repository) fn checked_path(
    path: &str,
    limits: TrackingLimits,
) -> Result<(), StorageError> {
    if limits.paths == 0
        || limits.path_bytes == 0
        || limits.components == 0
        || limits.io_buffer_bytes == 0
    {
        return Err(StorageError::state("tracking limits must be nonzero"));
    }
    if path.is_empty()
        || path.len() > limits.path_bytes
        || path.contains(['\0', '\\'])
        || path.starts_with('/')
        || path.split('/').count() > limits.components
        || path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
        || path
            .split('/')
            .next()
            .is_some_and(|part| part.eq_ignore_ascii_case(".gossil"))
    {
        return Err(StorageError::state("invalid tracking path"));
    }
    #[cfg(target_os = "macos")]
    if !path.is_ascii() {
        return Err(StorageError::state(
            "non-ASCII platform collision semantics are not qualified",
        ));
    }
    Ok(())
}

/// Check a name that a read of a version takes: the path of a working file, as
/// [`checked_path`] checks it, or a captured path `.gossil/capture/NAME/REL`, whose part
/// `NAME/REL` [`checked_path`] checks. Only the manifest of a check-in C of a compartment
/// may hold such a name, as `may_hold_captures` of `recorded_history.rs` rules. The folder
/// `.gossil/capture` itself is refused here, and only the filter of a diff takes it.
/// # Arguments
/// * `path` - The name, from the root.
/// * `limits` - The path ceilings.
/// # Returns
/// Success for a valid name.
/// # Errors
/// The refusals of [`checked_path`].
pub(in crate::storage::repository) fn checked_name(
    path: &str,
    limits: TrackingLimits,
) -> Result<(), StorageError> {
    use crate::storage::repository::compartment_branch::CAPTURED;
    if path.len() > limits.path_bytes {
        return Err(StorageError::state("invalid tracking path"));
    }
    match path.strip_prefix(CAPTURED) {
        Some(rest) => checked_path(rest, limits),
        None => checked_path(path, limits),
    }
}

/// Open the exact registration identity; no symlink component is followed.
/// # Arguments
/// * `path` - Canonical absolute root pathname.
/// * `device` - Registered filesystem device number.
/// * `inode` - Registered directory inode number.
/// # Returns
/// Owned no-follow root descriptor with its retained ancestry.
/// # Errors
/// Refuses traversal failures, spelling mismatches and a changed root identity.
pub(in crate::storage::repository) fn open_root(
    path: &Path,
    device: u64,
    inode: u64,
) -> Result<OpenedRoot, StorageError> {
    OpenedRoot::open(path, device, inode)
}

/// Give the first entry of an open root other than the names that the caller skips,
/// read by its descriptor.
/// # Arguments
/// * `root` - The open root.
/// * `skip` - The names that do not count, such as `.gossil`.
/// # Returns
/// The name of the first other entry in the order of the folder, or `None` when the
/// folder holds no other entry.
/// # Errors
/// Refuses a failure to read the folder.
pub(in crate::storage::repository) fn first_entry(
    root: &OpenedRoot,
    skip: &[&[u8]],
) -> Result<Option<Vec<u8>>, StorageError> {
    let mut first = None;
    // The read stops at the first other entry, by a refusal that only this caller sees.
    let read = unix::entries(root.descriptor(), |name| {
        if skip.contains(&name) {
            return Ok(());
        }
        first = Some(name.to_vec());
        Err(StorageError::state("an entry was found"))
    });
    match (read, first) {
        (_, Some(name)) => Ok(Some(name)),
        (read, None) => read.map(|_| None),
    }
}

/// Turn the result of a system call into the error that it set.
/// # Arguments
/// * `result` - The result, negative on failure.
/// # Returns
/// Success, or the error of the call.
fn called(result: libc::c_int) -> std::io::Result<()> {
    if result < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// A folder that one export makes for itself, beside the new folder DIR, with mode 0700
/// and a random name. The export writes into it, then moves it to DIR in one step that
/// never replaces an entry.
pub(in crate::storage::repository) struct Staging {
    /// The folder above DIR, held for lookups, which also holds the staging folder.
    parent: File,
    /// Its path, which must still name it at the move.
    parent_path: std::path::PathBuf,
    /// The name of the staging folder in that folder.
    name: CString,
    /// The held staging folder.
    root: OpenedRoot,
    /// True once the folder is DIR.
    moved: std::cell::Cell<bool>,
}

impl Drop for Staging {
    /// Remove a staging folder that never became DIR, as on an early return.
    fn drop(&mut self) {
        if !self.moved.get() {
            let _ = self.remove();
        }
    }
}

/// How the move of a staging folder to DIR ended.
pub(in crate::storage::repository) enum Moved {
    /// DIR is the staging folder now.
    Done,
    /// An entry appeared at DIR, and the move left it alone.
    Appeared,
    /// The file system cannot move a folder without the risk of a replace.
    Unsupported(std::io::Error),
    /// Another failure, with the staging folder left in place.
    Failed(std::io::Error),
}

impl Staging {
    /// Make the staging folder in the folder above DIR.
    /// # Arguments
    /// * `parent_path` - The folder above DIR, resolved, with no symbolic link.
    /// * `name` - The name of the staging folder.
    /// # Returns
    /// The held staging folder.
    /// # Errors
    /// Refuses a folder above DIR that changed while it opened, and a failed system
    /// call. A staging folder that this call made and cannot hold goes away again.
    pub(in crate::storage::repository) fn make(
        parent_path: &Path,
        name: &[u8],
    ) -> Result<Self, StorageError> {
        use std::os::unix::fs::MetadataExt;
        let parent = unix::search_directory(parent_path).map_err(unix::io)?;
        let facts = unix::Facts::read(&parent)?;
        let meta = std::fs::symlink_metadata(parent_path).map_err(unix::io)?;
        if !meta.is_dir() || (meta.dev(), meta.ino()) != (facts.device, facts.inode) {
            return Err(StorageError::state(format!(
                "the folder {} changed while the export opened it",
                parent_path.display()
            )));
        }
        let child = unix::name(name)?;
        // SAFETY: the descriptor and the name stay live through the call.
        called(unsafe { libc::mkdirat(parent.as_raw_fd(), child.as_ptr(), 0o700) })
            .map_err(unix::io)?;
        let stat = unix::entry_stat(&parent, &child).map_err(unix::io)?;
        #[allow(clippy::unnecessary_cast, reason = "the types differ by platform")]
        let (device, inode) = (stat.st_dev as u64, stat.st_ino as u64);
        match OpenedRoot::open(
            &parent_path.join(std::ffi::OsStr::from_bytes(name)),
            device,
            inode,
        ) {
            Ok(root) => Ok(Self {
                parent,
                parent_path: parent_path.to_owned(),
                name: child,
                root,
                moved: std::cell::Cell::new(false),
            }),
            Err(error) => {
                // Only the empty folder that this call made goes away.
                let ours = unix::entry_stat(&parent, &child).is_ok_and(|now| {
                    #[allow(clippy::unnecessary_cast, reason = "the types differ by platform")]
                    let same = (now.st_dev as u64, now.st_ino as u64) == (device, inode);
                    same
                });
                // SAFETY: the descriptor and the name stay live through the call.
                let _ = ours.then(|| unsafe {
                    libc::unlinkat(parent.as_raw_fd(), child.as_ptr(), libc::AT_REMOVEDIR)
                });
                Err(error)
            }
        }
    }

    /// Borrow the held staging folder, for the writes.
    /// # Returns
    /// The folder.
    pub(in crate::storage::repository) fn root(&self) -> &OpenedRoot {
        &self.root
    }

    /// Say whether the name in the folder above DIR still names the held staging folder.
    /// # Returns
    /// True when it does.
    pub(in crate::storage::repository) fn ours(&self) -> bool {
        unix::entry_stat(&self.parent, &self.name).is_ok_and(|stat| {
            #[allow(clippy::unnecessary_cast, reason = "the types differ by platform")]
            let identity = (stat.st_dev as u64, stat.st_ino as u64);
            identity == self.root.identity()
        })
    }

    /// Move the staging folder to DIR by the rename of the system that refuses a name
    /// that exists.
    ///
    /// The rename is `renameat2` with `RENAME_NOREPLACE` on Linux and `renameatx_np` with
    /// `RENAME_EXCL` on macOS. No other rename serves, so no move can replace an entry.
    /// # Arguments
    /// * `last` - The last part of DIR.
    /// # Returns
    /// How the move ended.
    pub(in crate::storage::repository) fn move_to(&self, last: &[u8]) -> Moved {
        let Ok(to) = unix::name(last) else {
            return Moved::Failed(std::io::Error::from(std::io::ErrorKind::InvalidInput));
        };
        if !self.ours() {
            return Moved::Failed(std::io::Error::other(
                "the staging folder of the export was moved or replaced",
            ));
        }
        // DIR must land where the checks of its path looked.
        let held = unix::Facts::read(&self.parent);
        if !std::fs::symlink_metadata(&self.parent_path).is_ok_and(|meta| {
            held.as_ref()
                .is_ok_and(|facts| (meta.dev(), meta.ino()) == (facts.device, facts.inode))
        }) {
            return Moved::Failed(std::io::Error::other(format!(
                "the folder {} was moved or replaced during the export",
                self.parent_path.display()
            )));
        }
        match write::native_rename_new(&self.parent, &self.name, &to) {
            Ok(()) => {
                self.moved.set(true);
                // The rename lasts through a power loss once the folder above is synced.
                let _ = File::open(&self.parent_path).and_then(|folder| folder.sync_all());
                Moved::Done
            }
            Err(error) if matches!(error.raw_os_error(), Some(libc::EEXIST | libc::ENOTEMPTY)) => {
                Moved::Appeared
            }
            Err(error)
                if matches!(
                    error.raw_os_error(),
                    Some(libc::EINVAL | libc::ENOSYS | libc::ENOTSUP)
                ) =>
            {
                Moved::Unsupported(error)
            }
            Err(error) => Moved::Failed(error),
        }
    }

    /// Remove the staging folder and each entry below it, through the descriptors that
    /// the export holds, with no symbolic link followed.
    /// # Returns
    /// Success when the staging folder is gone.
    /// # Errors
    /// Refuses a staging folder that its name no longer names, and a failed system call.
    pub(in crate::storage::repository) fn remove(&self) -> Result<(), StorageError> {
        // A staging folder that another process moved is left whole, where it went.
        if !self.ours() {
            return Err(StorageError::state(
                "the staging folder of the export was moved or replaced, so its path no longer names it",
            ));
        }
        clear(self.root.descriptor())?;
        // SAFETY: the descriptor and the name stay live through the call.
        called(unsafe {
            libc::unlinkat(
                self.parent.as_raw_fd(),
                self.name.as_ptr(),
                libc::AT_REMOVEDIR,
            )
        })
        .map_err(unix::io)
    }

    /// Give the path of the staging folder, for a message.
    /// # Returns
    /// The path.
    pub(in crate::storage::repository) fn path(&self) -> &Path {
        self.root.path()
    }
}

/// Remove each entry below an open folder, by descriptor, with no symbolic link
/// followed.
/// # Arguments
/// * `directory` - The open folder.
/// # Returns
/// Success when the folder is empty.
/// # Errors
/// Refuses a failed system call.
fn clear(directory: &File) -> Result<(), StorageError> {
    for entry in unix::entries(directory, |_| Ok(()))? {
        let child = unix::name(&entry.name)?;
        let flag = if entry.kind == unix::Kind::Directory {
            let below = unix::open_directory(directory, &child).map_err(unix::io)?;
            clear(&below)?;
            libc::AT_REMOVEDIR
        } else {
            0
        };
        // SAFETY: the descriptor and the name stay live through the call.
        called(unsafe { libc::unlinkat(directory.as_raw_fd(), child.as_ptr(), flag) })
            .map_err(unix::io)?;
    }
    Ok(())
}

/// Say whether a folder holds the database of a checkout.
///
/// The database is a folder `.gossil`, or a Fossil `_FOSSIL_`, `.fslckout` or `.fos`,
/// as [`unix::top_of_checkout`] reads them.
/// # Arguments
/// * `path` - An absolute folder, whose symbolic links are already resolved.
/// # Returns
/// True for a working copy of a Gossil repository or a Fossil checkout. A folder
/// that cannot be opened for a lookup gives false.
/// # Errors
/// Refuses a failed lookup of `.gossil` other than an absent name.
pub(in crate::storage::repository) fn holds_checkout(path: &Path) -> Result<bool, StorageError> {
    unix::search_directory(path).map_or(Ok(false), |folder| unix::top_of_checkout(&folder))
}

/// Open a recording root after charging descriptor ancestry and pathname buffers.
/// # Arguments
/// * `path` - Canonical registered root pathname.
/// * `device` - Registered native device.
/// * `inode` - Registered native inode.
/// * `work` - Borrowed whole-operation work ledger.
/// # Returns
/// Retained root and ancestry descriptors.
/// # Errors
/// Refuses exhausted work before traversal, invalid spelling or changed identity.
pub(in crate::storage::repository) fn open_root_budget(
    path: &Path,
    device: u64,
    inode: u64,
    work: &mut crate::storage::content::Budget,
) -> Result<OpenedRoot, StorageError> {
    let charge = path
        .components()
        .count()
        .checked_add(1)
        .and_then(|n| n.checked_mul((libc::PATH_MAX as usize).saturating_add(1024)))
        .and_then(|n| n.checked_mul(4))
        .and_then(|n| n.checked_add(path.as_os_str().as_encoded_bytes().len()))
        .ok_or_else(|| StorageError::state("recording root work overflow"))?;
    work.charge_decoded(charge)?;
    open_root(path, device, inode)
}

/// Say whether anything is at a tracked path, before a command reads it.
///
/// Status marks a tracked path with nothing at it as missing, and commit refuses it
/// with the name of the path. A leaf of any kind counts as present, so a capture
/// gives its own refusal of a symlink or a special file.
/// # Arguments
/// * `root` - Retained registered root descriptor.
/// * `path` - Exact relative tracked path.
/// * `limits` - Finite path and component bounds.
/// # Returns
/// `false` when the leaf or a directory of the path is absent, or when a directory of
/// the path is now a file, and `true` otherwise.
/// # Errors
/// Refuses an invalid path, a symlink in place of a directory of the path, and every
/// other filesystem failure.
pub(in crate::storage::repository) fn present(
    root: &OpenedRoot,
    path: &str,
    limits: TrackingLimits,
) -> Result<bool, StorageError> {
    checked_path(path, limits)?;
    root.holds(path)
}

/// Capture a regular descriptor without adopting neighboring or special files.
/// # Arguments
/// * `root` - Retained registered root descriptor and ancestry.
/// * `path` - Exact validated relative file pathname.
/// * `protected` - Database and sidecar names derived from the retained provider identity.
/// * `limits` - Finite pathname, component and read-buffer bounds.
/// * `remaining` - Largest working file that this capture reads.
/// # Returns
/// Transient working bytes, executable flag, modification time, descriptor facts and retained parent edges.
/// # Errors
/// Refuses invalid paths, protected identities, nonregular files, replaced ancestry or leaves, read races, exhausted bounds and filesystem failures.
#[cfg(test)]
pub(super) fn capture(
    root: &OpenedRoot,
    path: &str,
    protected: &[&Path],
    limits: TrackingLimits,
    remaining: u64,
) -> Result<Captured, StorageError> {
    capture_inner(
        root,
        path,
        protected,
        limits,
        remaining,
        None,
        RootCheck::EachFile,
    )
}

/// Capture using the whole recording operation's borrowed work ledger.
///
/// It checks the registered root path before and after the file. A command uses
/// [`Pass::capture`], which checks the root path once for the whole pass.
/// # Arguments
/// * `root` - Retained registered root descriptor.
/// * `path` - Exact relative tracked path.
/// * `protected` - Retained provider and sidecar paths.
/// * `limits` - Finite capture bounds.
/// * `remaining` - Largest working file that this capture reads.
/// * `work` - Shared operation ledger, charged before reading or allocation.
/// # Returns
/// Complete bytes, unchanged descriptor facts and retained parent edges.
/// # Errors
/// Refuses exhausted work, invalid paths, identity changes and I/O failures.
#[cfg(test)]
pub(super) fn capture_budget(
    root: &OpenedRoot,
    path: &str,
    protected: &[&Path],
    limits: TrackingLimits,
    remaining: u64,
    work: &mut crate::storage::content::Budget,
) -> Result<Captured, StorageError> {
    checked_path(path, limits)?;
    work.charge_decoded(root.capture_work_bytes(path, protected.len())?)?;
    capture_inner(
        root,
        path,
        protected,
        limits,
        remaining,
        Some(work),
        RootCheck::EachFile,
    )
}

/// Choose where a capture checks the registered root path.
#[derive(Clone, Copy)]
enum RootCheck<'p, 'a> {
    /// The capture checks the root path before the walk of the file and again after
    /// its read.
    #[cfg(test)]
    EachFile,
    /// The capture never checks the root path. The [`Pass`] that runs the capture
    /// checks it once before its first file and once after its last, and the capture
    /// compares the file with the protected identities of the pass.
    Pass(&'p Pass<'a>),
}

/// `Stat` holds the facts of a tracked file that a command read without its bytes.
#[derive(Clone)]
pub(in crate::storage::repository) struct Stat {
    /// The size of the file, in bytes.
    pub(in crate::storage::repository) size: u64,
    /// The modification time, in whole seconds.
    pub(in crate::storage::repository) mtime: i64,
    /// Native executable flag.
    pub(in crate::storage::repository) mode: i64,
    /// The inode and the change time, which a rename into place changes.
    pub(in crate::storage::repository) identity:
        Option<crate::storage::repository::signature::Identity>,
    /// The facts that the final recheck compares, as for a capture.
    pub(in crate::storage::repository) observed: Observed,
}

/// What [`Pass::observe_and_read`] read of a file.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::storage::repository) enum Read {
    /// The caller needed no byte, so nothing was read.
    Skipped,
    /// The whole file.
    Bytes(Vec<u8>),
    /// The system denied the open, as for a file with no read permission, so nothing
    /// was read, whether or not the caller needed the bytes.
    Denied,
}

/// The refusal of a file that changed after the command read or observed it, and
/// before the command ended.
/// # Arguments
/// * `path` - The tracked path.
/// # Returns
/// The refusal, which names the path.
pub(in crate::storage::repository) fn changed_after_read(path: &str) -> StorageError {
    StorageError::state(format!(
        "the file {path:?} changed while gossil read it; nothing was stored; run the command again"
    ))
}

/// Say whether the process runs as root, who opens every file whatever its mode.
///
/// A test of a file with no read permission stops early for root.
/// # Returns
/// True for the effective user 0.
#[cfg(test)]
pub(in crate::storage::repository) fn as_root() -> bool {
    // SAFETY: geteuid reads the effective user of the process and cannot fail.
    unsafe { libc::geteuid() == 0 }
}

/// The refusal of a file whose bytes a command needs but cannot read, in the words of
/// Fossil's `blob_read_from_file`.
/// # Arguments
/// * `full` - The path of the file under the root, from [`Pass::full_name`].
/// # Returns
/// The refusal.
pub(in crate::storage::repository) fn cannot_open(full: &str) -> StorageError {
    StorageError::state(format!("cannot open {full} for reading"))
}

#[cfg(test)]
thread_local! {
    /// A step that [`Pass::observe_and_read`] runs after it opens a file and before it
    /// reads it, so that a test can write the file between the two.
    pub(in crate::storage::repository) static BEFORE_READ: std::cell::Cell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::Cell::new(None) };
}

/// The suffixes of the files that SQLite keeps beside a database.
const SIDECARS: [&str; 3] = ["-journal", "-wal", "-shm"];

/// The name of the locator file in the `.gossil` directory of a checkout.
const LOCATOR: &[u8] = b"checkout.json";

/// The refusal of a command whose protected files or directories changed.
const CHANGED: &str = "the repository database, its directory or the checkout locator changed during the command; nothing was stored; run the command again";

/// Give the device and inode of one entry of an open directory, with no symlink
/// followed.
/// # Arguments
/// * `directory` - The open directory.
/// * `name` - The name of the entry.
/// # Returns
/// The device and inode, or `None` when no entry has the name.
/// # Errors
/// Refuses a lookup that fails for a reason other than an absent entry.
fn identity_at(
    directory: &File,
    name: &std::ffi::CStr,
) -> Result<Option<(u64, u64)>, StorageError> {
    // The casts match `MetadataExt::dev` and `ino`. `dev_t` is signed on macOS.
    #[allow(clippy::unnecessary_cast, reason = "the types differ by platform")]
    Ok(unix::entry_stat_if_present(directory, name)?
        .map(|stat| (stat.st_dev as u64, stat.st_ino as u64)))
}

/// `Guard` identifies the repository's own files and directories by device and inode,
/// and not by path.
///
/// A hard link gives a file a second path, and a rename of a
/// directory changes the path of every file below it. The device and inode stay the
/// same. So the guard knows each protected directory by the identity of a
/// descriptor that it holds open, and each protected file by its identity in such a
/// directory. [`Guard::check`] takes every identity again and refuses the command
/// when one has changed. The protected objects are:
///
/// - The directory of the database, held open. Its identity must also be the one
///   that the store saw when it opened the database, and its path must still name it.
/// - The database, whose identity the store kept when it opened it.
/// - The journal, WAL and shared-memory files of SQLite in that directory. SQLite
///   can create them during a command, so the guard looks them up each time.
/// - The `.gossil` directory of the checkout, held open, which the root must still
///   hold.
/// - The locator `checkout.json` in it.
///
/// A [`Pass`] runs the check when it begins, when it ends, and before it opens any
/// file that could be one of these objects: see [`Guard::suspect`].
///
/// The guard stops a command from taking the repository's own files into a check-in
/// by accident, through a hard link, a rename or a checkout inside the directory of
/// the database. A second mount of that directory, such as an overlay or a bind
/// mount on another device, shows its files with another device number. A WAL that
/// SQLite has deleted has no name in the held directory, even when a hard link or a
/// rename keeps it in the checkout. Both are outside the guard.
pub(in crate::storage::repository) struct Guard {
    /// The device and inode of the database, from the open of the store.
    database: (u64, u64),
    /// The name of the database in its directory.
    name: std::ffi::CString,
    /// The path of the directory of the database.
    path: std::path::PathBuf,
    /// The directory of the database, held open for lookups.
    directory: File,
    /// The device and inode of the held directory of the database.
    directory_identity: (u64, u64),
    /// The name of each sidecar of the database, in the order of [`SIDECARS`].
    sidecars: Vec<std::ffi::CString>,
    /// The identity of the entry `.gossil` of the root, when there is one.
    gossil_identity: Option<(u64, u64)>,
    /// The `.gossil` directory of the checkout, held open for lookups, when there is
    /// one.
    gossil: Option<File>,
    /// The name of the locator in the `.gossil` directory.
    locator_name: std::ffi::CString,
    /// The identity of the locator, when there is one.
    locator: Option<(u64, u64)>,
}

impl Guard {
    /// Open the directory of the database and the `.gossil` directory of the
    /// checkout, take the identity of each protected object, and check them.
    /// # Arguments
    /// * `database` - The resolved path of the database.
    /// * `identity` - The device and inode of the database, from the open of the store.
    /// * `directory` - The device and inode of its directory, from a lookup of its path
    ///   when the store opened the database.
    /// * `root` - Retained registered root, whose `.gossil` directory the guard opens.
    /// # Returns
    /// The guard.
    /// # Errors
    /// Refuses a path with no directory or name, a directory other than the one that
    /// the store opened, a directory that does not hold the database, a `.gossil`
    /// directory that cannot be searched, and filesystem failures.
    pub(in crate::storage::repository) fn new(
        database: &Path,
        identity: (u64, u64),
        directory: (u64, u64),
        root: &OpenedRoot,
    ) -> Result<Self, StorageError> {
        use std::os::unix::ffi::OsStrExt;
        let (Some(parent), Some(base)) = (database.parent(), database.file_name()) else {
            return Err(StorageError::state("repository database has no directory"));
        };
        let held = unix::search_directory(parent)
            .map_err(|e| StorageError::caused("repository directory cannot be opened", e))?;
        let opened = Facts::read(&held)?;
        if (opened.device, opened.inode) != directory {
            return Err(StorageError::state(CHANGED));
        }
        let mut sidecars = Vec::new();
        for suffix in SIDECARS {
            let mut name = base.as_bytes().to_vec();
            name.extend_from_slice(suffix.as_bytes());
            sidecars.push(unix::name(&name)?);
        }
        let gossil = root.locator_directory()?;
        let locator_name = unix::name(LOCATOR)?;
        let locator = match &gossil {
            Some(folder) => identity_at(folder, &locator_name).map_err(|e| {
                StorageError::caused(
                    "the .gossil directory of the checkout cannot be searched",
                    e,
                )
            })?,
            None => None,
        };
        let guard = Self {
            database: identity,
            name: unix::name(base.as_bytes())?,
            path: parent.to_owned(),
            directory: held,
            directory_identity: directory,
            sidecars,
            gossil_identity: root.entry_identity(b".gossil")?,
            gossil,
            locator_name,
            locator,
        };
        guard.check(root)?;
        Ok(guard)
    }

    /// Check every protected identity, and give the identity of each protected file.
    ///
    /// It is the only check of the guard. The path of the directory of the database must
    /// still name the held directory, and the held directory must still hold the
    /// database. The root must still hold the same `.gossil` entry, and the held
    /// `.gossil` directory the same locator. Sidecars may appear, so the check looks
    /// them up and gives each one that it finds.
    /// # Arguments
    /// * `root` - Retained registered root.
    /// # Returns
    /// The device and inode of the database, of each sidecar that exists and of the
    /// locator.
    /// # Errors
    /// Refuses a protected identity that changed, and filesystem failures.
    fn check(&self, root: &OpenedRoot) -> Result<Vec<(u64, u64)>, StorageError> {
        let named = std::fs::metadata(&self.path)
            .ok()
            .map(|value| (value.dev(), value.ino()));
        let locator = match &self.gossil {
            Some(folder) => identity_at(folder, &self.locator_name)?,
            None => None,
        };
        if named != Some(self.directory_identity)
            || identity_at(&self.directory, &self.name)? != Some(self.database)
            || root.entry_identity(b".gossil")? != self.gossil_identity
            || locator != self.locator
        {
            return Err(StorageError::state(CHANGED));
        }
        let mut found = vec![self.database];
        found.extend(locator);
        for name in &self.sidecars {
            found.extend(identity_at(&self.directory, name)?);
        }
        Ok(found)
    }

    /// Say whether a name in a directory is one of the repository's own files or
    /// directories, by the identity of the directory and the name, and not by any file.
    ///
    /// A write never creates, replaces or removes the database, a sidecar of it, the
    /// `.gossil` directory or anything in it, even before SQLite creates a sidecar.
    /// # Arguments
    /// * `parent` - The device and inode of the directory that holds the name.
    /// * `name` - The name.
    /// # Returns
    /// Whether the name is protected.
    fn protects_name(&self, parent: (u64, u64), name: &[u8]) -> bool {
        (parent == self.directory_identity
            && (name == self.name.as_bytes()
                || self
                    .sidecars
                    .iter()
                    .any(|sidecar| sidecar.as_bytes() == name)))
            || Some(parent) == self.gossil_identity
    }

    /// Say whether a directory is one that the guard holds, which is the directory
    /// of the database or the `.gossil` directory.
    /// # Arguments
    /// * `identity` - The device and inode of the directory.
    /// # Returns
    /// Whether a write must never remove or replace the directory.
    fn protects_directory(&self, identity: (u64, u64)) -> bool {
        identity == self.directory_identity || Some(identity) == self.gossil_identity
    }

    /// Say whether a file could be a protected file, and so whether a pass must run
    /// [`Guard::check`] before it opens the file.
    ///
    /// A protected file is the database, the locator or a sidecar, each a name in a
    /// held directory. A file in the checkout can be one only in these cases:
    ///
    /// - It has a second name.
    /// - Its checkout name is itself in a held directory, as in a checkout inside the
    ///   directory of the database.
    /// - Its identity is one that the pass already knows. The renamed database and
    ///   locator stay known, and so does each sidecar that a check found.
    ///
    /// Any other file has its checkout name as its only name, so it is not a protected
    /// file, and the pass skips the check. A check never finds a protected file on a
    /// device other than the devices of the two held directories, of the database and
    /// of the locator. The rule counts the devices of the database and the locator
    /// because of overlay mounts. An overlay mount shows its directories on the
    /// overlay device, and each file on the device of the layer that holds it. A
    /// second mount of a protected file, such as an overlay, FUSE or NFS mount of the
    /// directory of the database, can show it on yet another device. That case is
    /// outside the guard.
    /// # Arguments
    /// * `identity` - The device and inode of the file.
    /// * `links` - The number of names of the file.
    /// * `parent` - The device and inode of the directory that holds its checkout name.
    /// * `known` - Whether the pass knows the identity as protected.
    /// # Returns
    /// Whether the pass must check before it opens the file.
    fn suspect(&self, identity: (u64, u64), links: u64, parent: (u64, u64), known: bool) -> bool {
        let devices = [
            Some(self.directory_identity.0),
            self.gossil_identity.map(|(device, _)| device),
            Some(self.database.0),
            self.locator.map(|(device, _)| device),
        ];
        devices.contains(&Some(identity.0))
            && (known
                || links != 1
                || parent == self.directory_identity
                || Some(parent) == self.gossil_identity)
    }
}

/// `Pass` is one pass of a command over many tracked files, and holds what it checks
/// once for all of them.
///
/// A pass checks the registered root path once when it begins, and the caller checks
/// it again with [`Pass::finish`] after the last file. Each file opens relative to the
/// held root descriptor, whose identity matched the registration when it opened. So
/// a pass reaches the files of the registered directory whatever the path names
/// meanwhile. If the path names another directory at the end, [`Pass::finish`]
/// refuses the command, which then stores nothing.
///
/// The pass refuses a file whose device and inode are those of a protected file. It
/// reads the identity of each protected path when it begins. With a guard, it runs
/// [`Guard::check`] when it begins, in [`Pass::finish`], and before each file that
/// [`Guard::suspect`] names, so it refuses the command when a protected identity
/// changed. It keeps each identity that it finds for the rest of the pass, so a
/// sidecar that goes away stays protected. [`Pass::capture`] also reads the protected
/// paths again for each file.
pub(in crate::storage::repository) struct Pass<'a> {
    /// The held registered root.
    root: &'a OpenedRoot,
    /// The device and inode of each protected file that the pass has found.
    protected: std::cell::RefCell<Vec<(u64, u64)>>,
    /// The guard of the command, when it has one.
    guard: Option<&'a Guard>,
    /// The directory of the last path that [`Pass::open`] or [`Pass::observe_and_read`]
    /// walked, with its edges. A command takes its paths in path order, so the next
    /// path is often in the same directory, and the pass walks to it once. A pass that
    /// writes forgets it, in [`Pass::forget_directory`], and so does each
    /// [`Pass::recheck`], which walks again for each file.
    last: std::cell::RefCell<Option<(String, std::sync::Arc<unix::Parent>)>>,
    /// True for a pass that writes private bytes outside each working copy, as
    /// `gos v capture export` does. Its new files have mode 0600 and its new folders
    /// 0700, before the umask, from the moment that they exist.
    private: bool,
}

impl<'a> Pass<'a> {
    /// Check the root path, and read the identities of the protected paths.
    /// # Arguments
    /// * `root` - Retained registered root descriptor.
    /// * `protected` - Database and sidecar names from the retained provider identity.
    /// # Returns
    /// The pass, with no guard.
    /// # Errors
    /// Refuses a replaced root or ancestor, and a protected path whose metadata fails
    /// for a reason other than its absence.
    #[cfg(test)]
    pub(in crate::storage::repository) fn begin(
        root: &'a OpenedRoot,
        protected: &[&Path],
    ) -> Result<Self, StorageError> {
        Self::start(root, protected, None)
    }

    /// Check the root path, and take the identities of the protected paths and of the
    /// guard.
    /// # Arguments
    /// * `root` - Retained registered root descriptor.
    /// * `protected` - Database and sidecar names from the retained provider identity.
    /// * `guard` - The identities of the repository's own files.
    /// # Returns
    /// The pass.
    /// # Errors
    /// Refuses a replaced root or ancestor, a protected path whose metadata fails for a
    /// reason other than its absence, and a failed lookup of a sidecar or of the locator.
    pub(in crate::storage::repository) fn guarded(
        root: &'a OpenedRoot,
        protected: &[&Path],
        guard: &'a Guard,
    ) -> Result<Self, StorageError> {
        Self::start(root, protected, Some(guard))
    }

    /// Check the root path of a folder outside each working copy, and take the
    /// identities of the protected paths, for a pass that writes private bytes there.
    ///
    /// The pass has no guard, because the folder holds no locator. Each file that it
    /// makes has mode 0600 and each folder 0700, before the umask, so no other user
    /// can open one while the pass writes it. An executable file gets 0700.
    /// # Arguments
    /// * `root` - The held descriptor of the folder.
    /// * `protected` - The SQLite file and its sidecars.
    /// # Returns
    /// The pass.
    /// # Errors
    /// As for [`Pass::guarded`].
    pub(in crate::storage::repository) fn private(
        root: &'a OpenedRoot,
        protected: &[&Path],
    ) -> Result<Self, StorageError> {
        let mut pass = Self::start(root, protected, None)?;
        pass.private = true;
        Ok(pass)
    }

    /// Check the root path, and take the identities of the protected files.
    /// # Arguments
    /// * `root` - Retained registered root descriptor.
    /// * `protected` - Database and sidecar names from the retained provider identity.
    /// * `guard` - The identities of the repository's own files, when there is a guard.
    /// # Returns
    /// The pass.
    /// # Errors
    /// As for [`Pass::guarded`].
    fn start(
        root: &'a OpenedRoot,
        protected: &[&Path],
        guard: Option<&'a Guard>,
    ) -> Result<Self, StorageError> {
        root.recheck()?;
        let mut identities = Vec::new();
        for path in protected {
            match std::fs::metadata(path) {
                Ok(value) => identities.push((value.dev(), value.ino())),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(e) => return Err(StorageError::caused("tracking protected metadata", e)),
            }
        }
        if let Some(guard) = guard {
            identities.extend(guard.check(root)?);
        }
        Ok(Self {
            root,
            protected: std::cell::RefCell::new(identities),
            guard,
            last: std::cell::RefCell::new(None),
            private: false,
        })
    }

    /// Give the open directory that holds a path, and the edges that reached it.
    ///
    /// It walks from the held root, as [`unix::OpenedRoot::parent_within`] does, unless
    /// the last path of the pass was in the same directory. Then it gives the directory
    /// of that walk again. The final recheck of a command runs in a new pass, and
    /// [`Pass::recheck`] forgets the directory before each file. So it walks again for
    /// each file, and compares each directory with the one that the pass saw.
    /// # Arguments
    /// * `path` - Exact relative tracked path, already checked.
    /// # Returns
    /// The directory and its edges.
    /// # Errors
    /// Refuses the errors of the walk.
    fn parent_of(&self, path: &str) -> Result<std::sync::Arc<unix::Parent>, StorageError> {
        let directory = path.rsplit_once('/').map_or("", |(directory, _)| directory);
        if let Some((key, parent)) = self.last.borrow().as_ref()
            && key == directory
        {
            return Ok(parent.clone());
        }
        let parent = std::sync::Arc::new(self.root.parent_within(path)?);
        *self.last.borrow_mut() = Some((directory.to_owned(), parent.clone()));
        Ok(parent)
    }

    /// Say whether an entry of any kind is at a tracked path, with no symlink followed.
    ///
    /// It looks in the directory of the path through [`Pass::parent_of`]. When that
    /// walk fails, as for an absent directory, it gives the answer of
    /// [`unix::OpenedRoot::holds`], which walks from the root and tells an absent
    /// directory from a failure.
    /// # Arguments
    /// * `path` - Exact relative tracked path.
    /// * `limits` - Finite path bounds.
    /// # Returns
    /// Whether an entry is there.
    /// # Errors
    /// Refuses an invalid path, a symlink or file in place of a directory and other
    /// filesystem failures, as [`present`] does.
    pub(in crate::storage::repository) fn present(
        &self,
        path: &str,
        limits: TrackingLimits,
    ) -> Result<bool, StorageError> {
        checked_path(path, limits)?;
        let Ok(parent) = self.parent_of(path) else {
            return self.root.holds(path);
        };
        let leaf = unix::name(path.rsplit('/').next().unwrap_or(path).as_bytes())?;
        Ok(unix::entry_stat_if_present(&parent.directory, &leaf)?.is_some())
    }

    /// Forget the directory of the last path, before the pass changes the tree or
    /// before [`Pass::recheck`] walks again.
    pub(in crate::storage::repository) fn forget_directory(&self) {
        self.last.borrow_mut().take();
    }

    /// Say whether a device and inode are those of a protected file.
    ///
    /// With a guard, it first runs [`Guard::check`] when [`Guard::suspect`] names the
    /// file, and keeps each identity that the check gives.
    /// # Arguments
    /// * `identity` - The device and inode of a working file.
    /// * `links` - The number of names of the file.
    /// * `parent` - The device and inode of the directory that holds the file.
    /// # Returns
    /// Whether the file is protected.
    /// # Errors
    /// Refuses a protected identity that changed, and a failed lookup.
    fn reserved(
        &self,
        identity: (u64, u64),
        links: u64,
        parent: (u64, u64),
    ) -> Result<bool, StorageError> {
        let known = self.protected.borrow().contains(&identity);
        let Some(guard) = self.guard else {
            return Ok(known);
        };
        if !guard.suspect(identity, links, parent, known) {
            return Ok(known);
        }
        let found = guard.check(self.root)?;
        let mut protected = self.protected.borrow_mut();
        for value in found {
            if !protected.contains(&value) {
                protected.push(value);
            }
        }
        Ok(protected.contains(&identity))
    }

    /// Refuse a leaf whose device and inode are those of a protected file.
    /// # Arguments
    /// * `seen` - The facts of the leaf, read before any open.
    /// * `parent` - The device and inode of the directory that holds the leaf.
    /// # Returns
    /// Success when the leaf is not protected.
    /// # Errors
    /// Refuses a protected leaf, and each error of [`Pass::reserved`].
    fn refuse_reserved(&self, seen: &Facts, parent: (u64, u64)) -> Result<(), StorageError> {
        if self.reserved((seen.device, seen.inode), seen.links, parent)? {
            return Err(StorageError::state("selected repository path is reserved"));
        }
        Ok(())
    }

    /// Check the root path again after the last file of the pass, and with a guard
    /// every protected identity.
    /// # Returns
    /// Success when the registered path still names the held root and no protected
    /// identity changed.
    /// # Errors
    /// Refuses a replaced root or ancestor, a changed protected identity and a failed
    /// lookup.
    pub(in crate::storage::repository) fn finish(self) -> Result<(), StorageError> {
        self.root.recheck()?;
        if let Some(guard) = self.guard {
            guard.check(self.root)?;
        }
        Ok(())
    }

    /// Open a tracked leaf through the held root, and read its facts.
    ///
    /// It refuses a protected leaf through [`unix::Parent::regular`] before it opens
    /// it, so that it never closes a descriptor of the database.
    /// # Arguments
    /// * `path` - Exact relative tracked path, already checked.
    /// # Returns
    /// The directory edges of the path and the facts of the leaf.
    /// # Errors
    /// Refuses a nonregular or protected leaf and filesystem failures.
    fn open(&self, path: &str) -> Result<(std::sync::Arc<unix::Parent>, Facts), StorageError> {
        let parent = self.parent_of(path)?;
        let name = unix::name(path.rsplit('/').next().unwrap_or(path).as_bytes())?;
        // A file with no read permission still has facts, as Fossil's `stat` gives them.
        let facts = match parent.regular_or_denied(&name, |seen| {
            self.refuse_reserved(seen, parent.identity(self.root))
        })? {
            unix::Leaf::Open(file) => Facts::read(&file)?,
            unix::Leaf::Denied(facts, _) => facts,
        };
        Ok((parent, facts))
    }

    /// Give the path of a tracked file under the registered root, as Fossil names it in
    /// its messages.
    /// # Arguments
    /// * `path` - Exact relative tracked path.
    /// # Returns
    /// The root path and the tracked path, joined.
    pub(in crate::storage::repository) fn full_name(&self, path: &str) -> String {
        self.root.path().join(path).display().to_string()
    }

    /// Say whether anything is at a path once a final symlink is followed, as Fossil's
    /// `file_isdir` asks with `stat`. A symlink that leads nowhere is nothing.
    /// # Arguments
    /// * `path` - Exact relative path.
    /// * `limits` - Finite path bounds.
    /// # Returns
    /// Whether the path reaches an object.
    /// # Errors
    /// Refuses an invalid path, a symlink in place of a directory of the path, and other
    /// filesystem failures, as [`Pass::present`] does.
    pub(in crate::storage::repository) fn found(
        &self,
        path: &str,
        limits: TrackingLimits,
    ) -> Result<bool, StorageError> {
        if !self.present(path, limits)? {
            return Ok(false);
        }
        Ok(self.followed_kind(path)?.is_some())
    }

    /// Say whether the object at a present path is an ordinary file for Fossil.
    ///
    /// For Fossil, an ordinary file is a regular file once a final symlink is followed,
    /// or a symlink that leads nowhere.
    ///
    /// Fossil's `vfile_check_signature` refuses each other object, such as a directory, a
    /// FIFO or a symlink to a directory, as "not an ordinary file".
    /// # Arguments
    /// * `path` - Exact relative path, already checked.
    /// # Returns
    /// Whether the object is an ordinary file.
    /// # Errors
    /// Refuses an absent directory of the path, a symlink in its place, and other
    /// filesystem failures.
    pub(in crate::storage::repository) fn ordinary(
        &self,
        path: &str,
    ) -> Result<bool, StorageError> {
        Ok(matches!(
            self.followed_kind(path)?,
            None | Some(unix::Kind::File)
        ))
    }

    /// Give the kind of the object at a present path once a final symlink is followed.
    /// # Arguments
    /// * `path` - Exact relative path, already checked.
    /// # Returns
    /// The kind, or `None` for a symlink that leads nowhere.
    /// # Errors
    /// Refuses an absent directory of the path, a symlink in its place, and other
    /// filesystem failures.
    fn followed_kind(&self, path: &str) -> Result<Option<unix::Kind>, StorageError> {
        let parent = self.parent_of(path)?;
        let leaf = unix::name(path.rsplit('/').next().unwrap_or(path).as_bytes())?;
        Ok(unix::followed_kind(&parent.directory, &leaf))
    }

    /// Read a tracked file whole, as commit does for each changed file.
    ///
    /// The capture walks from the held root descriptor and does not check the root
    /// path. The pass checks the root path before its first file and after its last.
    /// The capture still makes every other check for each file. It follows no
    /// symlink. The leaf must be a regular file, and it must not be a protected path,
    /// whose metadata the capture reads again for this file. The capture refuses a
    /// protected leaf before it opens it. After the read, each directory edge opens
    /// again from its retained parent, and the leaf opens again only when it still has
    /// the same facts.
    /// # Arguments
    /// * `path` - Exact relative tracked path.
    /// * `protected` - Database and sidecar names from the retained provider identity.
    /// * `limits` - Finite capture bounds.
    /// * `remaining` - Largest working file that this capture reads.
    /// * `work` - Shared operation ledger, charged before reading or allocation.
    /// # Returns
    /// Complete bytes, unchanged descriptor facts and retained parent edges.
    /// # Errors
    /// Refuses exhausted work, invalid paths, protected, nonregular or replaced leaves,
    /// replaced directory edges, read races and filesystem failures.
    pub(in crate::storage::repository) fn capture(
        &self,
        path: &str,
        protected: &[&Path],
        limits: TrackingLimits,
        remaining: u64,
        work: &mut crate::storage::content::Budget,
    ) -> Result<Captured, StorageError> {
        checked_path(path, limits)?;
        let lookups = protected.len().saturating_add(self.lookups());
        work.charge_decoded(self.root.capture_work_bytes(path, lookups)?)?;
        capture_inner(
            self.root,
            path,
            protected,
            limits,
            remaining,
            Some(work),
            RootCheck::Pass(self),
        )
    }

    /// Count the lookups that one check of a file makes: each sidecar, the database,
    /// its directory, the `.gossil` entry and the locator.
    /// # Returns
    /// The number of lookups, or 0 with no guard.
    fn lookups(&self) -> usize {
        self.guard.map_or(0, |guard| guard.sidecars.len() + 4)
    }

    /// Read the facts of a tracked file, and not its bytes.
    ///
    /// It opens the file as a capture does, with no symlink followed, and refuses the
    /// same files before the open: a special file and a protected identity. It keeps
    /// the same facts for the final recheck.
    /// # Arguments
    /// * `path` - Exact relative tracked path.
    /// * `limits` - Finite capture bounds.
    /// * `work` - Shared operation ledger, charged before the traversal.
    /// # Returns
    /// The size, time and mode of the file, and its facts for the final recheck.
    /// # Errors
    /// Refuses exhausted work, invalid paths, nonregular or protected leaves and
    /// filesystem failures.
    pub(in crate::storage::repository) fn observe(
        &self,
        path: &str,
        limits: TrackingLimits,
        work: &mut crate::storage::content::Budget,
    ) -> Result<Stat, StorageError> {
        checked_path(path, limits)?;
        let lookups = self.protected.borrow().len().saturating_add(self.lookups());
        work.charge_decoded(self.root.capture_work_bytes(path, lookups)?)?;
        let (parent, facts) = self.open(path)?;
        Ok(Stat {
            size: facts.size,
            mtime: facts.mtime,
            mode: i64::from(facts.mode & 0o111 != 0),
            identity: facts.identity(),
            observed: Observed {
                edges: parent.identities(),
                facts,
            },
        })
    }

    /// Read the facts of a tracked file, and its bytes too when `wanted` asks for them,
    /// through one walk and one open.
    ///
    /// It opens the file as [`Pass::observe`] does and refuses the same files. When
    /// `wanted` gives `true` for the facts, it reads the open file whole, and refuses a
    /// file whose facts change during the read. Unlike [`Pass::capture`], it does not
    /// open the path again after the read. A caller that stores the bytes must check the
    /// path again with [`Pass::recheck`] before its transaction commits.
    ///
    /// A file with no read permission gives its facts, as Fossil's `stat` does, and the
    /// read is [`Read::Denied`] whatever `wanted` says. The caller decides from the facts
    /// whether it needed the bytes.
    /// # Arguments
    /// * `path` - Exact relative tracked path.
    /// * `limits` - Finite capture bounds.
    /// * `remaining` - Largest working file that this read holds.
    /// * `work` - Shared operation ledger, charged before the traversal and the read.
    /// * `wanted` - Says from the facts whether the bytes are needed.
    /// # Returns
    /// The facts, and the bytes when `wanted` asked for them.
    /// # Errors
    /// Refuses exhausted work, invalid paths, nonregular or protected leaves, a file over
    /// `remaining`, a file that changes during the read and filesystem failures.
    pub(in crate::storage::repository) fn observe_and_read(
        &self,
        path: &str,
        limits: TrackingLimits,
        remaining: u64,
        work: &mut crate::storage::content::Budget,
        wanted: impl FnOnce(&Stat) -> bool,
    ) -> Result<(Stat, Read), StorageError> {
        checked_path(path, limits)?;
        let lookups = self.protected.borrow().len().saturating_add(self.lookups());
        work.charge_decoded(self.root.capture_work_bytes(path, lookups)?)?;
        let parent = self.parent_of(path)?;
        let name = unix::name(path.rsplit('/').next().unwrap_or(path).as_bytes())?;
        let leaf = parent.regular_or_denied(&name, |seen| {
            self.refuse_reserved(seen, parent.identity(self.root))
        })?;
        let facts = match &leaf {
            unix::Leaf::Open(file) => Facts::read(file)?,
            unix::Leaf::Denied(facts, _) => facts.clone(),
        };
        let stat = Stat {
            size: facts.size,
            mtime: facts.mtime,
            mode: i64::from(facts.mode & 0o111 != 0),
            identity: facts.identity(),
            observed: Observed {
                edges: parent.identities(),
                facts,
            },
        };
        let mut file = match leaf {
            unix::Leaf::Open(file) => file,
            unix::Leaf::Denied(..) => return Ok((stat, Read::Denied)),
        };
        if !wanted(&stat) {
            return Ok((stat, Read::Skipped));
        }
        #[cfg(test)]
        if let Some(step) = BEFORE_READ.with(std::cell::Cell::take) {
            step();
        }
        let (bytes, seen) =
            unix::read_budget(&mut file, path, remaining, limits.io_buffer_bytes, work)?;
        // A write during the read changes the facts, and the bytes may then be torn.
        if seen != stat.observed.facts {
            return Err(changed_after_read(path));
        }
        Ok((stat, Read::Bytes(bytes)))
    }

    /// Say whether the leaf at a present tracked path is a regular file, with no
    /// symlink followed.
    /// # Arguments
    /// * `path` - Exact relative tracked path, already checked.
    /// # Returns
    /// `true` for a regular file, and `false` for any other leaf or for no leaf.
    /// # Errors
    /// Refuses an absent directory of the path, a symlink or a file in its place, and
    /// other filesystem failures.
    pub(in crate::storage::repository) fn regular_leaf(
        &self,
        path: &str,
    ) -> Result<bool, StorageError> {
        Ok(self.root.kind_within(path)? == Some(unix::Kind::File))
    }

    /// Check that a file is still the one that its capture or observation saw,
    /// without reading it again.
    ///
    /// The check forgets the directory of the last path, then walks the path again from
    /// the held root. It refuses a protected leaf before it opens it. So it finds a
    /// directory that another directory replaced after the check of an earlier file in
    /// it. It compares the identity of each directory on the path and
    /// every fact of the leaf: device, inode, mode, size and the modification and
    /// change times. A write to the file changes its change
    /// time, so the check finds it without a read of the bytes. On a filesystem with
    /// coarse times, a write of the same size in the same tick as the capture keeps
    /// every fact, and the check does not find it.
    /// # Arguments
    /// * `path` - Exact relative tracked path.
    /// * `before` - The facts that the capture or observation saw.
    /// # Returns
    /// Success when each directory and the leaf are unchanged.
    /// # Errors
    /// Refuses a replaced directory, a changed or replaced leaf, a protected leaf and
    /// filesystem failures.
    pub(in crate::storage::repository) fn recheck(
        &self,
        path: &str,
        before: &Observed,
    ) -> Result<(), StorageError> {
        self.forget_directory();
        let (parent, facts) = self.open(path)?;
        if !parent.same_identities(&before.edges) {
            return Err(StorageError::state("checkout parent replaced"));
        }
        if facts != before.facts {
            return Err(changed_after_read(path));
        }
        Ok(())
    }
}

/// The rules of a directory walk, from the options of `add` and the settings of the
/// repository, as `fossil add` takes them.
pub(in crate::storage::repository) struct WalkRules<'a> {
    /// Whether the walk enters names that begin with `.`.
    pub(in crate::storage::repository) dotfiles: bool,
    /// The patterns of `--ignore` or of the setting `ignore-glob`.
    pub(in crate::storage::repository) ignore: crate::glob::Glob,
    /// The patterns of `--clean` or of the setting `clean-glob`, which `fossil add`
    /// also leaves out.
    pub(in crate::storage::repository) clean: crate::glob::Glob,
    /// The paths that the compartments claim, or `None` for no claim. The walk leaves
    /// out each path that only a default pattern claims, and reports it with
    /// [`Found::Claimed`]. It enters a folder and gives a working file that a native
    /// compartment claims as it gives any other, and add tracks it for that compartment.
    pub(in crate::storage::repository) claims: Option<&'a crate::compartment_paths::Claims>,
}

impl WalkRules<'_> {
    /// Give the claim of an entry.
    /// # Arguments
    /// * `path` - The path relative to the root.
    /// * `directory` - Whether the entry is a folder, which is also tried with a final `/`.
    /// # Returns
    /// The compartment, or `None` for a default pattern that no compartment holds, and
    /// the pattern; or `None` when no pattern claims the entry, or when a native
    /// compartment with a known ID claims it, which add tracks.
    /// # Errors
    /// Refuses a path over the candidate ceiling of the patterns.
    fn claimed(
        &self,
        path: &str,
        directory: bool,
    ) -> Result<Option<(Option<String>, String)>, StorageError> {
        let Some(claims) = self.claims else {
            return Ok(None);
        };
        claims
            .entry(path, directory)
            .map(|found| {
                found.filter(|claim| claim.id.is_none()).map(|claim| {
                    (
                        claim.compartment.map(str::to_owned),
                        claim.pattern.to_owned(),
                    )
                })
            })
            .map_err(StorageError::state)
    }

    /// Say whether a path matches an ignore or a clean pattern.
    /// # Arguments
    /// * `path` - The path relative to the root; a directory ends with `/`.
    /// # Returns
    /// Whether a pattern of either list matches the path.
    /// # Errors
    /// Refuses a path over the candidate ceiling of the patterns.
    fn ignored(&self, path: &str) -> Result<bool, StorageError> {
        Ok(self.matched(path)?.is_some())
    }

    /// Give the list whose pattern matches a path, the ignore list first.
    /// # Arguments
    /// * `path` - The path relative to the root; a directory ends with `/`.
    /// # Returns
    /// [`Left::Ignore`] or [`Left::Clean`], or `None` when no pattern matches.
    /// # Errors
    /// Refuses a path over the candidate ceiling of the patterns.
    fn matched(&self, path: &str) -> Result<Option<Left>, StorageError> {
        for (glob, list) in [(&self.ignore, Left::Ignore), (&self.clean, Left::Clean)] {
            let hit = glob
                .glob_match(path.as_bytes())
                .map_err(|e| StorageError::caused("add ignore pattern", e))?;
            if hit > 0 {
                return Ok(Some(list));
            }
        }
        Ok(None)
    }

    /// Say whether the walk leaves an entry out by the dot-file rule or by a pattern,
    /// the two rules of the walk that the settings of the repository decide.
    ///
    /// The walk drops a name that begins with `.` unless the rules ask for dot files.
    /// It then drops a path that a pattern matches, and a folder that a pattern matches
    /// with a final `/`. A path over the ceiling of a path is never matched.
    /// # Arguments
    /// * `name` - The last name of the entry.
    /// * `child` - The path of the entry relative to the root.
    /// * `directory` - Whether the entry is a folder.
    /// * `limits` - The path ceiling.
    /// # Returns
    /// The rule that leaves the entry out, or `None` when the walk goes on with it.
    /// # Errors
    /// Refuses a path over the candidate ceiling of the patterns.
    fn leaves_out(
        &self,
        name: &[u8],
        child: &str,
        directory: bool,
        limits: TrackingLimits,
    ) -> Result<Option<Left>, StorageError> {
        if name.first() == Some(&b'.') && !self.dotfiles {
            return Ok(Some(Left::Dot));
        }
        if child.len() > limits.path_bytes {
            return Ok(None);
        }
        match self.matched(child)? {
            Some(list) => Ok(Some(list)),
            None if directory => self.matched(&format!("{child}/")),
            None => Ok(None),
        }
    }

    /// Say whether the walk of `gos v add .` would leave a path out by the dot-file rule,
    /// by a pattern or by the name of a working file, for a path that holds no working
    /// file yet, such as a path of the tree that `gos v land` would add to `trunk`.
    ///
    /// The walk meets each folder of the path before the path, so this tries each
    /// folder, from the root down, and then the path, by the rule of [`Pass::walk`]. The
    /// last name is a working file, so [`file_left_out`] tries it last, as the walk does.
    /// It does not try a symbolic link, the SQLite file itself or a folder that holds
    /// another working copy, which the walk finds on disk.
    /// # Arguments
    /// * `path` - A path from the root, such as `src/.env`.
    /// * `limits` - The path ceiling.
    /// # Returns
    /// The folder or the path that the walk leaves out, and the rule, or `None` when the
    /// walk reaches the path.
    /// # Errors
    /// Refuses a path over the candidate ceiling of the patterns.
    pub(in crate::storage::repository) fn skips<'p>(
        &self,
        path: &'p str,
        limits: TrackingLimits,
    ) -> Result<Option<(&'p str, Left)>, StorageError> {
        let mut end = 0;
        for name in path.split('/') {
            end += name.len();
            let child = &path[..end];
            let directory = end < path.len();
            if let Some(rule) = self.leaves_out(name.as_bytes(), child, directory, limits)? {
                return Ok(Some((child, rule)));
            }
            // The walk never enters a folder `.gossil`, and tries the last name, a working
            // file, by its name.
            let left = if directory {
                folder_left_out(name.as_bytes())
            } else {
                file_left_out(name.as_bytes(), end == name.len())
            };
            if let Some(rule) = left {
                return Ok(Some((child, rule)));
            }
            end += 1;
        }
        Ok(None)
    }
}

/// The rule by which the walk of `gos v add` leaves an entry out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::storage::repository) enum Left {
    /// Its name begins with `.`, and the walk takes no dot files.
    Dot,
    /// A pattern of `--ignore` or of the setting `ignore-glob` matches it.
    Ignore,
    /// A pattern of `--clean` or of the setting `clean-glob` matches it.
    Clean,
    /// It is a working file whose name Fossil reserves for its checkout database, by
    /// [`fossil_reserved`].
    Reserved,
    /// It is a working file whose name is that of a copy of `gos v backup`, by
    /// [`backup_copy`].
    Backup,
    /// It is a folder `.gossil`, in any letter case, by [`folder_left_out`].
    Gossil,
}

/// Say whether the walk of `gos v add` leaves a folder out by its name alone, whatever the
/// options and the settings say. It never enters a folder `.gossil`, in any letter case,
/// which holds the locator of a working copy. A named add refuses a path in one too.
/// # Arguments
/// * `name` - The last name of the folder.
/// # Returns
/// [`Left::Gossil`] for such a name, else `None`.
pub(in crate::storage::repository) fn folder_left_out(name: &[u8]) -> Option<Left> {
    name.eq_ignore_ascii_case(b".gossil")
        .then_some(Left::Gossil)
}

/// Say whether a path of a tree has a name that the walk of `gos v add` leaves out whatever
/// the options and the settings say, and that a named add refuses too: a folder of
/// [`folder_left_out`], or a last name of [`file_left_out`].
/// # Arguments
/// * `path` - A path from the root.
/// # Returns
/// Whether no add takes the path.
pub(in crate::storage::repository) fn never_added(path: &str) -> bool {
    let (folders, last) = path.rsplit_once('/').unwrap_or(("", path));
    let folder = !folders.is_empty()
        && folders
            .split('/')
            .any(|name| folder_left_out(name.as_bytes()).is_some());
    folder || file_left_out(last.as_bytes(), folders.is_empty()).is_some()
}

/// Say whether the walk of `gos v add` leaves a working file out by its name alone,
/// whatever the options and the settings say. A named add refuses such a name too.
/// # Arguments
/// * `name` - The last name of the working file.
/// * `top` - Whether the working file is at the root of the working copy.
/// # Returns
/// [`Left::Reserved`] for a name that Fossil reserves, else [`Left::Backup`] for the
/// name of a copy of `gos v backup`, else `None`.
pub(in crate::storage::repository) fn file_left_out(name: &[u8], top: bool) -> Option<Left> {
    if fossil_reserved(name, top) {
        Some(Left::Reserved)
    } else if backup_copy(name) {
        Some(Left::Backup)
    } else {
        None
    }
}

/// What a walk found below a directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::storage::repository) enum Found {
    /// A regular file that add may track.
    File(String),
    /// An entry that the walk left out, with the reason that add tells the user. The
    /// path is for display, with each byte that is not UTF-8 replaced. The bytes are
    /// the exact path, so they tell two such entries apart.
    Skipped(String, &'static str, Vec<u8>),
    /// An entry that a compartment claims, with its exact path, whether it is a folder,
    /// the compartment, or `None` for a default pattern that no compartment holds, and
    /// the pattern. The walk does not enter such a folder.
    Claimed(String, Vec<u8>, bool, Option<String>, String),
}

/// Say whether a name is one that Fossil gives its checkout database and the
/// journals of it, which `fossil add` never adds.
///
/// It follows `file_is_reserved_name` of Fossil's `file.c`: the name, less a suffix
/// `-wal`, `-shm` or `-journal`, is `_FOSSIL_` or `.fslckout`, in any case, or ends
/// with one of them when it has a suffix. At the root the legacy name `.fos` counts
/// too, as `fossil_reserved_name` lists it.
/// # Arguments
/// * `name` - The name of the entry.
/// * `top` - Whether the entry is at the root of the checkout.
/// # Returns
/// Whether Fossil reserves the name.
pub(in crate::storage::repository) fn fossil_reserved(name: &[u8], top: bool) -> bool {
    let lower = name.to_ascii_lowercase();
    let mut base: &[u8] = &lower;
    let mut suffixed = false;
    for tail in [&b"-wal"[..], b"-shm", b"-journal"] {
        if let Some(rest) = base.strip_suffix(tail) {
            base = rest;
            suffixed = true;
            break;
        }
    }
    let names: &[&[u8]] = &[b"_fossil_", b".fslckout"];
    names.contains(&base)
        || (top && base == b".fos")
        || (suffixed && names.iter().any(|reserved| base.ends_with(reserved)))
}

/// The reason that add gives for a copy of a repository that `gos v backup` made.
pub(in crate::storage::repository) const BACKUP_COPY: &str =
    "it is a copy of the repository that gos v backup made, which holds all private data";

/// Say whether a file name is that of a copy of a repository that `gos v backup` makes,
/// or of a SQLite file beside one.
///
/// The names have these forms:
///
/// - `REPO.before-restore-YYYYMMDDTHHMMSSZ`, the copy from before a restore, with `-N`
///   after it for a second restore in the same second
/// - `.restore-PID-NANOS`, the copy of a backup for a restore
/// - `.NAME.backup-PID-NANOS`, the file that a backup writes first
///
/// Each holds all private data, so add never tracks one, even with `--dotfiles`.
/// # Arguments
/// * `name` - The last name of the path.
/// # Returns
/// True for such a name, with or without `-wal`, `-shm` or `-journal`.
pub(in crate::storage::repository) fn backup_copy(name: &[u8]) -> bool {
    let mut base = name;
    for tail in [&b"-wal"[..], b"-shm", b"-journal"] {
        if let Some(rest) = base.strip_suffix(tail) {
            base = rest;
            break;
        }
    }
    let digits = |part: &[u8]| !part.is_empty() && part.iter().all(u8::is_ascii_digit);
    // PID-NANOS, two runs of digits joined by one `-`.
    let stamp = |tail: &[u8]| {
        let mut parts = tail.splitn(2, |byte| *byte == b'-');
        matches!((parts.next(), parts.next()), (Some(a), Some(b)) if digits(a) && digits(b))
    };
    if let Some(tail) = base.strip_prefix(b".restore-") {
        return stamp(tail);
    }
    if base.first() == Some(&b'.')
        && let Some(at) = find(base, b".backup-")
        && at > 1
        && stamp(&base[at + b".backup-".len()..])
    {
        return true;
    }
    if let Some(at) = find(base, b".before-restore-") {
        let tail = &base[at + b".before-restore-".len()..];
        let (time, counter) = match tail.iter().position(|byte| *byte == b'-') {
            Some(dash) => (&tail[..dash], Some(&tail[dash + 1..])),
            None => (tail, None),
        };
        return at > 0
            && time.len() == 16
            && digits(&time[..8])
            && time[8] == b'T'
            && digits(&time[9..15])
            && time[15] == b'Z'
            && counter.is_none_or(digits);
    }
    false
}

/// Give the offset of the last match of `needle` in `haystack`.
/// # Arguments
/// * `haystack` - The bytes to search.
/// * `needle` - The bytes to find.
/// # Returns
/// The offset of the last match, or `None`.
fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .rposition(|window| window == needle)
}

impl Pass<'_> {
    /// Give the kind of the entry at a path, with no symlink followed.
    /// # Arguments
    /// * `path` - Exact relative path, already checked.
    /// # Returns
    /// Whether the path names a directory.
    /// # Errors
    /// Refuses an absent directory of the path, a symlink in its place and other
    /// filesystem failures.
    pub(in crate::storage::repository) fn is_directory(
        &self,
        path: &str,
    ) -> Result<bool, StorageError> {
        Ok(self.root.kind_within(path)? == Some(unix::Kind::Directory))
    }

    /// Say whether a path below the root is a regular file or a folder, with no symlink
    /// followed.
    /// # Arguments
    /// * `path` - A path from the root of the working copy.
    /// # Returns
    /// Whether the entry is a regular file or a folder.
    /// # Errors
    /// Refuses a failed lookup for a reason other than an absent entry.
    pub(in crate::storage::repository) fn is_file_or_directory(
        &self,
        path: &str,
    ) -> Result<bool, StorageError> {
        Ok(matches!(
            self.root.kind_within(path)?,
            Some(unix::Kind::Directory | unix::Kind::File)
        ))
    }

    /// Say whether the root of the working copy holds an entry `.git`, a folder, a file
    /// as in a linked Git worktree, or any other kind.
    ///
    /// Git then holds the code, so add tracks no code path there (decision 9). The lookup is relative to the held root, with no symlink
    /// followed, and reads no Git data.
    /// # Returns
    /// Whether the entry is there.
    /// # Errors
    /// Refuses a failed lookup for a reason other than an absent entry.
    pub(in crate::storage::repository) fn git_worktree(&self) -> Result<bool, StorageError> {
        Ok(self.root.kind_within(".git")?.is_some())
    }

    /// Walk a directory of the checkout, as `fossil add DIR` does, and give each
    /// regular file below it that add may track.
    ///
    /// The walk follows `vfile_scan` of Fossil's `vfile.c` and `add_files_in_sfile`
    /// of its `add.c`. It opens each directory from the held root, with no symlink
    /// followed, and reads each entry with `lstat`. It leaves out:
    ///
    /// - a name that begins with `.`, unless the rules ask for dot files;
    /// - a path that an ignore or clean pattern matches, and a directory when a
    ///   pattern matches its path with a final `/`, even when the name is not UTF-8;
    /// - a directory named `.gossil`, in any case and at any depth, the selected
    ///   repository and its sidecars, and Fossil's checkout database names;
    /// - a directory below the start that is the root of another Gossil or Fossil
    ///   checkout, as `vfile_top_of_checkout` does. An entry with a Fossil
    ///   database name counts when its size, after any symlink, is at least 1,024
    ///   bytes;
    /// - a FIFO, socket or device.
    ///
    /// It also leaves out each path that a compartment claims, and a folder when a
    /// pattern claims its path with or without a final `/`, after the ignore patterns.
    /// It gives each with [`Found::Claimed`].
    ///
    /// It reports a symlink, a name that is not UTF-8 and a path that Gossil does not
    /// track as skipped, with the reason, unless a pattern leaves it out first.
    /// Fossil follows a symlink. Gossil opens the checkout without following one, so
    /// a path cannot lead out of it.
    /// # Arguments
    /// * `start` - Exact relative path of the directory, or `""` for the root.
    /// * `rules` - The dot-file rule and the patterns.
    /// * `limits` - Finite path and component bounds.
    /// * `work` - Shared operation ledger, charged for each entry.
    /// * `found` - Receives each file and each skipped entry, in the order of the walk.
    /// # Returns
    /// Success after the whole walk.
    /// # Errors
    /// Refuses a directory that is replaced or unreadable during the walk, a pattern
    /// failure and exhausted work. The refusal of a failed filesystem call names the
    /// path, through [`at_path`].
    pub(in crate::storage::repository) fn walk(
        &self,
        start: &str,
        rules: &WalkRules,
        limits: TrackingLimits,
        work: &mut crate::storage::content::Budget,
        found: &mut Vec<Found>,
    ) -> Result<(), StorageError> {
        // vfile_scan matches the start directory, with a final `/`, before it reads it.
        if !start.is_empty() && rules.ignored(&format!("{start}/"))? {
            return Ok(());
        }
        let directory = self
            .root
            .directory_within(start)
            .map_err(|error| at_path(error, start))?;
        self.walk_directory(&directory, start, rules, limits, work, found)
    }

    /// Walk one open directory, and each directory below it.
    /// # Arguments
    /// * `directory` - The open directory.
    /// * `path` - Its path relative to the root, or `""` for the root.
    /// * `rules` - The dot-file rule and the patterns.
    /// * `limits` - Finite path and component bounds.
    /// * `work` - Shared operation ledger.
    /// * `found` - Receives each file and each skipped entry.
    /// # Returns
    /// Success after the whole directory.
    /// # Errors
    /// As for [`Pass::walk`].
    fn walk_directory(
        &self,
        directory: &File,
        path: &str,
        rules: &WalkRules,
        limits: TrackingLimits,
        work: &mut crate::storage::content::Budget,
        found: &mut Vec<Found>,
    ) -> Result<(), StorageError> {
        let top = path.is_empty();
        let held = Facts::read(directory)?;
        let identity = (held.device, held.inode);
        let listed = unix::entries(directory, |name| {
            // A saturated sum is over every budget, so the charge refuses it.
            work.charge_decoded(name.len().saturating_add(path.len()).saturating_add(256))
        })
        .map_err(|error| at_path(error, path))?;
        #[cfg(test)]
        if let Some(step) = WALK_LISTED.with(|slot| slot.take()) {
            step();
        }
        for entry in listed {
            let lossy = String::from_utf8_lossy(&entry.name);
            let child = if top {
                lossy.to_string()
            } else {
                format!("{path}/{lossy}")
            };
            // The exact path of the entry. Each directory of `path` was walked, so its
            // name is UTF-8 and only the last name can differ from `child`.
            let exact = || {
                [
                    path.as_bytes(),
                    if top { &b""[..] } else { b"/" },
                    &entry.name,
                ]
                .concat()
            };
            // The dot-file rule, then the patterns, leave a name out silently, even a
            // name that is not UTF-8, as in Fossil. A path over the ceiling of a path
            // cannot be matched or tracked. A directory is matched with a final `/` too.
            let folder = entry.kind == unix::Kind::Directory;
            if rules
                .leaves_out(&entry.name, &child, folder, limits)?
                .is_some()
            {
                continue;
            }
            // A claim of a compartment keeps a path out after the patterns of Fossil, and
            // the walk tells why.
            if child.len() <= limits.path_bytes
                && let Some((compartment, pattern)) = rules.claimed(&child, folder)?
            {
                found.push(Found::Claimed(child, exact(), folder, compartment, pattern));
                continue;
            }
            let Ok(name) = std::str::from_utf8(&entry.name) else {
                found.push(Found::Skipped(child, "its name is not UTF-8", exact()));
                continue;
            };
            // A walk never enters a `.gossil` directory below its start, at any depth:
            // it holds the locator of a checkout. Add refuses a named start in one. A
            // file of that name is tracked, as in Fossil.
            if entry.kind == unix::Kind::Directory && folder_left_out(name.as_bytes()).is_some() {
                continue;
            }
            match entry.kind {
                unix::Kind::Directory => {
                    if checked_path(&child, limits).is_err() {
                        found.push(Found::Skipped(
                            child,
                            "Gossil does not track its path",
                            exact(),
                        ));
                        continue;
                    }
                    let opened = unix::child_directory(directory, name.as_bytes())
                        .map_err(|error| at_path(error, &child))?;
                    if unix::top_of_checkout(&opened).map_err(|error| at_path(error, &child))? {
                        continue;
                    }
                    self.walk_directory(&opened, &child, rules, limits, work, found)?;
                }
                unix::Kind::File => {
                    let left = file_left_out(name.as_bytes(), top);
                    if left == Some(Left::Reserved)
                        || self.reserved((entry.device, entry.inode), entry.links, identity)?
                    {
                        continue;
                    }
                    if left == Some(Left::Backup) {
                        found.push(Found::Skipped(child, BACKUP_COPY, exact()));
                        continue;
                    }
                    if checked_path(&child, limits).is_err() {
                        found.push(Found::Skipped(
                            child,
                            "Gossil does not track its path",
                            exact(),
                        ));
                        continue;
                    }
                    found.push(Found::File(child));
                }
                unix::Kind::Symlink => {
                    found.push(Found::Skipped(child, "it is a symlink", exact()))
                }
                unix::Kind::Other => {}
            }
        }
        Ok(())
    }
}

#[cfg(test)]
thread_local! {
    /// A test sets a step here, and a capture runs it after it reads its file and
    /// before it opens the file again.
    static CAPTURE_READ: std::cell::Cell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::Cell::new(None) };
    /// A test sets a step here, and a walk runs it after it lists a directory and
    /// before it opens the directories that it found.
    static WALK_LISTED: std::cell::Cell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::Cell::new(None) };
}

/// The refusal of a failed filesystem call, which [`at_path`] completes with a path.
const SYSCALL_FAILED: &str = "checkout filesystem syscall failed";

/// The refusal of a path that is not a regular file, which [`at_path`] completes.
pub(super) const NOT_REGULAR: &str = "expected regular checkout leaf";

/// Name the path in the refusal of a failed filesystem call, such as an unreadable
/// directory or file, and in the refusal [`NOT_REGULAR`] of a path that is not a
/// regular file. Keep every other refusal as it is.
/// # Arguments
/// * `error` - The refusal.
/// * `path` - The path relative to the root, or `""` for the root.
/// # Returns
/// The refusal, with the path when the call failed or the path is not a regular file.
pub(in crate::storage::repository) fn at_path(mut error: StorageError, path: &str) -> StorageError {
    let shown = if path.is_empty() { "." } else { path };
    if error.operation == SYSCALL_FAILED {
        error.operation = format!("{SYSCALL_FAILED} at {shown:?}");
    } else if error.operation == NOT_REGULAR {
        error.operation = format!(
            "{NOT_REGULAR} at {shown:?}: it is a directory, a symlink or another kind of file, not a regular file"
        );
    }
    error
}

/// Name the path in the refusal of a tracked file that a commit reads, as [`at_path`]
/// does, and give the way out when the path is no longer a regular file.
/// # Arguments
/// * `error` - The refusal.
/// * `path` - The tracked path.
/// # Returns
/// The refusal, with the path, and for a path that is not a regular file the two ways
/// out: put the file back, or stop tracking it.
pub(in crate::storage::repository) fn at_tracked(error: StorageError, path: &str) -> StorageError {
    let leaf = error.operation == NOT_REGULAR;
    let mut error = at_path(error, path);
    if leaf {
        error.operation.push_str(&format!(
            ". Put the file back, or stop tracking it with gos v rm --path {path:?}"
        ));
    }
    error
}

/// Share descriptor validation while optionally charging recording work.
/// # Arguments
/// * `root` - Retained registered root descriptor.
/// * `path` - Exact relative tracked path.
/// * `protected` - Retained provider and sidecar paths.
/// * `limits` - Finite capture bounds.
/// * `remaining` - Largest working file that this capture reads.
/// * `work` - Optional shared recording ledger.
/// * `check` - Whether this capture checks the root path itself, or its pass does.
/// # Returns
/// Complete bytes, stable descriptor facts and retained parent edges.
/// # Errors
/// Refuses capture, identity, allocation and work-limit failures.
fn capture_inner(
    root: &OpenedRoot,
    path: &str,
    protected: &[&Path],
    limits: TrackingLimits,
    remaining: u64,
    work: Option<&mut crate::storage::content::Budget>,
    check: RootCheck<'_, '_>,
) -> Result<Captured, StorageError> {
    checked_path(path, limits)?;
    let parent = match check {
        #[cfg(test)]
        RootCheck::EachFile => root.parent(path)?,
        RootCheck::Pass(_) => root.parent_within(path)?,
    };
    let name = unix::name(path.rsplit('/').next().unwrap().as_bytes())?;
    let pass = match check {
        #[cfg(test)]
        RootCheck::EachFile => None,
        RootCheck::Pass(pass) => Some(pass),
    };
    // Each refusal of a protected file comes before the open, so that no descriptor
    // of the database is opened and closed: see [`unix::Parent::regular`]. A file with
    // no read permission is refused by its path, as `fossil commit` refuses it.
    let leaf = parent.regular_or_denied(&name, |seen| {
        reject_protected((seen.device, seen.inode), protected)?;
        match pass {
            Some(pass) => pass.refuse_reserved(seen, parent.identity(root)),
            None => Ok(()),
        }
    })?;
    let mut file = match leaf {
        unix::Leaf::Open(file) => file,
        unix::Leaf::Denied(..) => {
            return Err(cannot_open(&root.path().join(path).display().to_string()));
        }
    };
    let (bytes, facts) = match work {
        Some(work) => unix::read_budget(&mut file, path, remaining, limits.io_buffer_bytes, work)?,
        None => unix::read(&mut file, path, remaining, limits.io_buffer_bytes)?,
    };
    match check {
        #[cfg(test)]
        RootCheck::EachFile => parent.recheck(root)?,
        RootCheck::Pass(_) => parent.recheck_edges()?,
    }
    #[cfg(test)]
    if let Some(step) = CAPTURE_READ.with(|slot| slot.take()) {
        step();
    }
    // The leaf must have the same facts before the capture opens it again, so a
    // replaced leaf is never opened.
    let live = parent.regular(&name, |seen| {
        if seen == &facts {
            Ok(())
        } else {
            Err(StorageError::state("tracking leaf replaced"))
        }
    })?;
    require_same_leaf(&facts, &live)?;
    Ok(Captured {
        mode: i64::from(facts.mode & 0o111 != 0),
        mtime: facts.mtime,
        bytes,
        facts,
        parent,
    })
}

/// Compare the final opened leaf with captured descriptor facts.
/// # Arguments
/// * `before` - Facts retained from the complete read.
/// * `live` - Freshly opened exact leaf descriptor.
/// # Returns
/// Success when native identity and all metadata facts agree.
/// # Errors
/// Refuses replacement, metadata changes and descriptor metadata errors.
fn require_same_leaf(before: &Facts, live: &File) -> Result<(), StorageError> {
    if &Facts::read(live)? != before {
        return Err(StorageError::state("tracking leaf replaced"));
    }
    Ok(())
}

/// Reject selected database and sidecar hard links by native identity.
/// The caller supplies names only from the store's retained resolved namespace;
/// appending sidecars to an unresolved symlink spelling is not sufficient.
/// # Arguments
/// * `actual` - The device and inode of the candidate, read before any open.
/// * `protected` - Resolved provider and sidecar names supplied by retained private identity.
/// # Returns
/// Success when no existing protected object shares the candidate identity.
/// # Errors
/// Refuses matching protected identities and metadata failures other than absent protected paths.
fn reject_protected(actual: (u64, u64), protected: &[&Path]) -> Result<(), StorageError> {
    for path in protected {
        match std::fs::metadata(path) {
            Ok(value) if (value.dev(), value.ino()) == actual => {
                return Err(StorageError::state("selected repository path is reserved"));
            }
            Ok(_) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(StorageError::caused("tracking protected metadata", e)),
        }
    }
    Ok(())
}

/// Repeat bounded capture and verify retained parent edges, exact bytes and descriptor metadata.
/// # Arguments
/// * `root` - Retained registered root descriptor and ancestry.
/// * `path` - Exact validated relative file pathname.
/// * `before` - Earlier bytes, descriptor facts and retained parent edges to verify.
/// * `protected` - Database and sidecar names derived from the retained provider identity.
/// * `limits` - Finite pathname, component and read-buffer bounds.
/// # Returns
/// Success when retained parent edges still match and a fresh capture matches the earlier bytes and facts.
/// # Errors
/// Propagates capture refusals and rejects replaced parent edges, filesystem failures and byte or metadata changes.
#[cfg(test)]
pub(super) fn recheck(
    root: &OpenedRoot,
    path: &str,
    before: &Captured,
    protected: &[&Path],
    limits: TrackingLimits,
) -> Result<(), StorageError> {
    let after = capture(root, path, protected, limits, before.bytes.len() as u64)?;
    before.parent.recheck(root)?;
    if before.facts != after.facts || before.bytes != after.bytes {
        return Err(changed_after_read(path));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    //! Exercise descriptor stability, protected objects and finite capture bounds.
    use super::*;

    /// The staging folder of an export moves to a new name, refuses a name that
    /// exists, stops on a system with no rename that keeps an entry, and goes away by
    /// its descriptors (D12, D13, D14, D15 of capture export).
    #[test]
    fn a_staging_folder_moves_only_to_a_new_name() {
        use std::os::unix::fs::PermissionsExt;
        let base = tempfile::tempdir().unwrap();
        let parent = std::fs::canonicalize(base.path()).unwrap();
        let make = |name: &str| {
            let staging = Staging::make(&parent, name.as_bytes()).unwrap();
            std::fs::create_dir(staging.path().join("sub")).unwrap();
            std::fs::write(staging.path().join("sub/f"), "x").unwrap();
            staging
        };
        let one = make(".gossil-export-one");
        assert_eq!(
            std::fs::metadata(one.path()).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert!(matches!(one.move_to(b"dir"), Moved::Done));
        assert_eq!(
            std::fs::read_to_string(parent.join("dir/sub/f")).unwrap(),
            "x"
        );
        // An entry at the name stays, and the staging folder goes away whole.
        let two = make(".gossil-export-two");
        assert!(matches!(two.move_to(b"dir"), Moved::Appeared));
        two.remove().unwrap();
        assert!(!parent.join(".gossil-export-two").exists());
        assert_eq!(
            std::fs::read_to_string(parent.join("dir/sub/f")).unwrap(),
            "x"
        );
        // With no rename that keeps an entry, nothing moves.
        let three = make(".gossil-export-three");
        write::NO_NATIVE_RENAME.with(|flag| flag.set(true));
        let moved = three.move_to(b"other");
        write::NO_NATIVE_RENAME.with(|flag| flag.set(false));
        assert!(matches!(moved, Moved::Unsupported(_)));
        assert!(!parent.join("other").exists());
        three.remove().unwrap();
        // A staging folder that another process moved is neither moved nor emptied.
        let four = make(".gossil-export-four");
        std::fs::rename(parent.join(".gossil-export-four"), parent.join("away")).unwrap();
        assert!(matches!(four.move_to(b"third"), Moved::Failed(_)));
        assert!(four.remove().is_err());
        assert_eq!(
            std::fs::read_to_string(parent.join("away/sub/f")).unwrap(),
            "x"
        );
        assert!(!parent.join("third").exists());
        // A name with NUL, a folder above DIR that is missing, and a folder above that
        // moved stop the move.
        let five = make(".gossil-export-five");
        assert!(matches!(five.move_to(b"a\0b"), Moved::Failed(_)));
        assert!(matches!(five.move_to(b"missing/x"), Moved::Failed(_)));
        five.remove().unwrap();
        let inner = parent.join("inner");
        std::fs::create_dir(&inner).unwrap();
        let six = Staging::make(&inner, b".gossil-export-six").unwrap();
        std::fs::rename(&inner, parent.join("inner-moved")).unwrap();
        std::fs::create_dir(&inner).unwrap();
        assert!(matches!(six.move_to(b"out"), Moved::Failed(_)));
        assert!(!inner.join("out").exists());
    }

    /// A staging folder is made only in a folder that its path names with no symbolic
    /// link, and one that it cannot hold goes away again.
    #[test]
    fn a_staging_folder_needs_a_folder_with_no_link() {
        let base = tempfile::tempdir().unwrap();
        let parent = std::fs::canonicalize(base.path()).unwrap();
        std::fs::create_dir(parent.join("real")).unwrap();
        std::os::unix::fs::symlink(parent.join("real"), parent.join("link")).unwrap();
        // The path names a link: refused before any folder is made.
        assert!(Staging::make(&parent.join("link"), b".gossil-export-x").is_err());
        // A link above the folder: the folder is made, then the walk refuses the link,
        // and the folder goes away.
        std::fs::create_dir(parent.join("real/below")).unwrap();
        assert!(Staging::make(&parent.join("link/below"), b".gossil-export-y").is_err());
        assert_eq!(
            std::fs::read_dir(parent.join("real/below"))
                .unwrap()
                .count(),
            0
        );
    }
    use std::{
        os::unix::{
            ffi::OsStrExt,
            fs::{PermissionsExt, symlink},
        },
        path::PathBuf,
    };

    /// A tracked path that is no longer a regular file names the path and both ways
    /// out; another refusal only gains the path.
    #[test]
    fn at_tracked_names_the_path_and_the_way_out() {
        let leaf = at_tracked(StorageError::state(NOT_REGULAR), "docs/a");
        assert_eq!(
            leaf.operation,
            "expected regular checkout leaf at \"docs/a\": it is a directory, a symlink or another kind of file, not a regular file. Put the file back, or stop tracking it with gos v rm --path \"docs/a\""
        );
        let other = at_tracked(StorageError::state("other refusal"), "docs/a");
        assert_eq!(other.operation, "other refusal");
    }

    /// Explicit finite bounds for deterministic descriptor controls.
    fn limits() -> TrackingLimits {
        TrackingLimits {
            paths: 16,
            path_bytes: 4096,
            components: 32,
            retained_bytes: 1048576,
            io_buffer_bytes: 1024,
        }
    }
    /// Open an existing canonical fixture root through its actual native identity.
    fn opened(path: &Path) -> OpenedRoot {
        let metadata = std::fs::metadata(path).unwrap();
        open_root(path, metadata.dev(), metadata.ino()).unwrap()
    }

    /// Captured bytes, mode and leaf identity are all rechecked through real descriptors.
    #[test]
    fn recheck_refuses_byte_mode_and_leaf_changes() {
        /// Select the change applied after the initial capture.
        enum Change {
            /// Replace the file contents in place.
            Bytes,
            /// Change the executable permission bits.
            Mode,
            /// Replace the pathname with another file.
            Leaf,
        }
        for change in [Change::Bytes, Change::Mode, Change::Leaf] {
            let temp = tempfile::tempdir().unwrap();
            let root = std::fs::canonicalize(temp.path()).unwrap();
            let leaf = root.join("file");
            std::fs::write(&leaf, b"original").unwrap();
            std::fs::set_permissions(&leaf, std::fs::Permissions::from_mode(0o600)).unwrap();
            let opened = opened(&root);
            let mut work = crate::storage::content::Budget::new(crate::storage::Limits {
                max_stored_bytes: 128,
                max_output_bytes: 128,
                max_total_stored_bytes: 128,
                max_total_decoded_bytes: 16 << 20,
            })
            .unwrap();
            let captured = capture_budget(&opened, "file", &[], limits(), 1024, &mut work).unwrap();
            let seen = capture_budget(&opened, "file", &[], limits(), 1024, &mut work)
                .unwrap()
                .observed();
            Pass::begin(&opened, &[])
                .unwrap()
                .recheck("file", &seen)
                .unwrap();
            match change {
                Change::Bytes => std::fs::write(&leaf, b"changed!").unwrap(),
                Change::Mode => {
                    std::fs::set_permissions(&leaf, std::fs::Permissions::from_mode(0o700)).unwrap()
                }
                Change::Leaf => {
                    std::fs::rename(&leaf, root.join("saved")).unwrap();
                    std::fs::write(&leaf, b"replacement").unwrap();
                }
            }
            let bytes = std::fs::read(&leaf).unwrap();
            let mode = std::fs::metadata(&leaf).unwrap().mode();
            assert!(
                recheck(&opened, "file", &captured, &[], limits()).is_err(),
                "accepted changed capture"
            );
            assert!(
                Pass::begin(&opened, &[])
                    .unwrap()
                    .recheck("file", &seen)
                    .is_err(),
                "recheck of facts accepted changed capture"
            );
            assert_eq!(std::fs::read(&leaf).unwrap(), bytes);
            assert_eq!(std::fs::metadata(&leaf).unwrap().mode(), mode);
        }
    }

    /// The captures of a pass, as commit runs them, consume one ledger across files
    /// and byte comparisons, and the final recheck charges nothing.
    #[test]
    fn recording_capture_uses_one_budget_before_file_reads() {
        use crate::storage::{Limits, content::Budget};
        let temp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(temp.path()).unwrap();
        std::fs::write(root.join("one"), b"abc").unwrap();
        std::fs::write(root.join("two"), b"def").unwrap();
        let root = opened(&root);
        let pass = Pass::begin(&root, &[]).unwrap();
        let budget = |decoded| {
            Budget::new(Limits {
                max_stored_bytes: 128,
                max_output_bytes: 128,
                max_total_stored_bytes: 128,
                max_total_decoded_bytes: decoded,
            })
            .unwrap()
        };
        // Descriptor/root traversal is charged in addition to file storage/copy work.
        let one = root.capture_work_bytes("one", 0).unwrap() as u64 + 10;
        let mut work = budget(1);
        assert!(pass.capture("one", &[], limits(), 3, &mut work).is_err());
        let mut work = budget(one * 2 - 1);
        let first = pass.capture("one", &[], limits(), 3, &mut work).unwrap();
        assert_eq!(first.bytes, b"abc");
        assert_eq!(
            pass.capture("two", &[], limits(), 3, &mut work)
                .err()
                .unwrap()
                .operation,
            "total decoded content limit"
        );
        // The final recheck compares facts, so it reads no byte and charges nothing.
        let mut work = budget(one * 2);
        let first = pass.capture("one", &[], limits(), 3, &mut work).unwrap();
        let charged = work.decoded();
        pass.recheck("one", &first.observed()).unwrap();
        assert_eq!(work.decoded(), charged);
        let mut work = budget(one);
        work.charge_decoded(1).unwrap();
        assert!(pass.capture("one", &[], limits(), 3, &mut work).is_err());
        pass.finish().unwrap();
    }

    /// Retained parent edges, the registered root and its ancestors refuse replacement.
    #[test]
    fn retained_parent_root_and_ancestor_replacements_are_refused() {
        /// Select the retained directory replaced before the recheck.
        enum Change {
            /// Replace the file's immediate parent.
            Parent,
            /// Replace the registered checkout root.
            Root,
            /// Replace an ancestor above the registered root.
            Ancestor,
        }
        for change in [Change::Parent, Change::Root, Change::Ancestor] {
            let temp = tempfile::tempdir().unwrap();
            let base = std::fs::canonicalize(temp.path()).unwrap();
            let ancestor = base.join("ancestor");
            let root = ancestor.join("root");
            std::fs::create_dir_all(root.join("dir")).unwrap();
            std::fs::write(root.join("dir/file"), b"original").unwrap();
            let opened = opened(&root);
            let parent = opened.parent("dir/file").unwrap();
            let captured = capture(&opened, "dir/file", &[], limits(), 1024).unwrap();
            let moved = match change {
                Change::Parent => root.join("dir"),
                Change::Root => root.clone(),
                Change::Ancestor => ancestor.clone(),
            };
            std::fs::rename(&moved, base.join("saved")).unwrap();
            std::fs::create_dir_all(root.join("dir")).unwrap();
            std::fs::write(root.join("dir/file"), b"outside replacement").unwrap();
            assert!(
                parent.recheck(&opened).is_err(),
                "accepted replaced ancestry"
            );
            assert!(recheck(&opened, "dir/file", &captured, &[], limits()).is_err());
            assert_eq!(
                std::fs::read(root.join("dir/file")).unwrap(),
                b"outside replacement"
            );
        }
    }

    /// A fresh ledger large enough for the small files of these tests.
    fn ledger() -> crate::storage::content::Budget {
        crate::storage::content::Budget::new(crate::storage::Limits {
            max_stored_bytes: 128,
            max_output_bytes: 128,
            max_total_stored_bytes: 128,
            max_total_decoded_bytes: 16 << 20,
        })
        .unwrap()
    }

    /// A file with no read permission gives its facts and [`Read::Denied`], whether or
    /// not the caller wanted its bytes, and its recheck passes on the same facts. A
    /// write between the open and the read is refused with the path, and no word of a
    /// commit. Root opens every file, so the denied part runs only for another user.
    /// # Panics
    /// Panics if a read gives another result or refusal.
    #[test]
    fn a_read_names_a_denied_open_and_a_file_written_during_it() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(temp.path()).unwrap();
        std::fs::write(root.join("a"), b"abc").unwrap();
        let opened = opened(&root);
        let mut work = ledger();
        let pass = Pass::begin(&opened, &[]).unwrap();
        let (_, read) = pass
            .observe_and_read("a", limits(), 64, &mut work, |_| true)
            .unwrap();
        assert_eq!(read, Read::Bytes(b"abc".to_vec()));
        let (_, read) = pass
            .observe_and_read("a", limits(), 64, &mut work, |_| false)
            .unwrap();
        assert_eq!(read, Read::Skipped);
        assert_eq!(pass.full_name("a"), root.join("a").display().to_string());
        let path = root.join("a");
        BEFORE_READ.with(|slot| {
            slot.set(Some(Box::new(move || {
                std::fs::write(&path, b"abcd").unwrap();
            })))
        });
        let error = pass
            .observe_and_read("a", limits(), 64, &mut work, |_| true)
            .err()
            .unwrap();
        BEFORE_READ.with(|slot| slot.set(None));
        assert_eq!(
            error.operation,
            "the file \"a\" changed while gossil read it; nothing was stored; run the command again"
        );
        assert_eq!(
            cannot_open("/r/a").operation,
            "cannot open /r/a for reading"
        );
        // Root opens every file, so the rest needs another user.
        let false = as_root() else { return };
        let file = root.join("a");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
        for wanted in [true, false] {
            let (stat, read) = pass
                .observe_and_read("a", limits(), 64, &mut work, |_| wanted)
                .unwrap();
            assert_eq!((stat.size, read), (4, Read::Denied), "{wanted}");
            pass.recheck("a", &stat.observed).unwrap();
        }
        assert_eq!(pass.observe("a", limits(), &mut work).unwrap().size, 4);
        // A capture, which commit makes of a file to store, refuses it by its path.
        let error = pass
            .capture("a", &[], limits(), 64, &mut work)
            .err()
            .unwrap();
        assert_eq!(
            error.operation,
            format!("cannot open {} for reading", file.display())
        );
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        pass.finish().unwrap();
    }

    /// A pass tells an ordinary file from a directory, a FIFO and a symlink to a
    /// directory, as Fossil does. It finds a path through a final symlink, so a symlink
    /// that leads nowhere is not found. A symlink in place of a directory of a path is
    /// refused with both names.
    /// # Panics
    /// Panics if a kind or a refusal differs.
    #[test]
    fn a_pass_follows_a_final_symlink_and_names_a_symlinked_folder() {
        let temp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(temp.path()).unwrap();
        std::fs::create_dir(root.join("dir")).unwrap();
        std::fs::write(root.join("file"), b"f").unwrap();
        std::os::unix::fs::symlink("file", root.join("to-file")).unwrap();
        std::os::unix::fs::symlink("dir", root.join("to-dir")).unwrap();
        std::os::unix::fs::symlink("nowhere", root.join("dangling")).unwrap();
        let fifo = std::ffi::CString::new(root.join("fifo").to_str().unwrap()).unwrap();
        // SAFETY: the name is a live NUL-terminated path, and mkfifo makes one new FIFO.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o644) }, 0);
        let opened = opened(&root);
        let pass = Pass::begin(&opened, &[]).unwrap();
        for (path, ordinary, found) in [
            ("file", true, true),
            ("to-file", true, true),
            ("dangling", true, false),
            ("dir", false, true),
            ("to-dir", false, true),
            ("fifo", false, true),
        ] {
            assert_eq!(pass.ordinary(path).unwrap(), ordinary, "{path}");
            assert_eq!(pass.found(path, limits()).unwrap(), found, "{path}");
        }
        assert!(!pass.found("absent", limits()).unwrap());
        assert!(!pass.found("absent/below", limits()).unwrap());
        for path in ["to-dir/x", "to-dir/x/y"] {
            let error = pass.found(path, limits()).err().unwrap();
            assert_eq!(
                error.operation,
                format!(
                    "\"to-dir\" is a symlink, and gossil follows no symlink to a folder, so it cannot look at {path:?}"
                )
            );
        }
        let error = present(&opened, "dir/../to-dir/x", limits()).err().unwrap();
        assert_eq!(error.operation, "invalid tracking path");
        std::fs::create_dir(root.join("dir/deeper")).unwrap();
        std::os::unix::fs::symlink("deeper", root.join("dir/link")).unwrap();
        let error = present(&opened, "dir/link/x", limits()).err().unwrap();
        assert!(
            error.operation.starts_with("\"dir/link\" is a symlink"),
            "{}",
            error.operation
        );
        pass.finish().unwrap();
    }

    /// A pass walks to a directory once for the paths in it, and keeps that directory
    /// when it is replaced in the middle of the pass. The final recheck runs in a new
    /// pass, which walks again for each file and refuses the replaced directory. It
    /// does so also when the file before was in the same directory. A pass that writes
    /// walks again after the write.
    /// # Panics
    /// Panics if fixture setup fails, or if a replaced directory passes the recheck.
    #[test]
    fn a_pass_walks_to_each_directory_once_and_the_recheck_walks_again() {
        let temp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(temp.path()).unwrap();
        std::fs::create_dir(root.join("dir")).unwrap();
        std::fs::write(root.join("dir/a"), b"a").unwrap();
        std::fs::write(root.join("dir/b"), b"b").unwrap();
        let opened = opened(&root);
        let mut work = crate::storage::content::Budget::new(crate::storage::Limits {
            max_stored_bytes: 128,
            max_output_bytes: 128,
            max_total_stored_bytes: 128,
            max_total_decoded_bytes: 16 << 20,
        })
        .unwrap();
        let pass = Pass::begin(&opened, &[]).unwrap();
        let first = pass.observe("dir/a", limits(), &mut work).unwrap();
        // The directory moves away, and another takes its name.
        std::fs::rename(root.join("dir"), root.join("old")).unwrap();
        std::fs::create_dir(root.join("dir")).unwrap();
        std::fs::write(root.join("dir/b"), b"new b").unwrap();
        // The pass reads b through the directory that it walked for a.
        let second = pass.observe("dir/b", limits(), &mut work).unwrap();
        assert_eq!(second.size, 1);
        assert_eq!(first.observed.edges, second.observed.edges);
        pass.finish().unwrap();
        // The recheck walks again, and refuses the directory that changed.
        let recheck = Pass::begin(&opened, &[]).unwrap();
        assert_eq!(
            recheck
                .recheck("dir/b", &second.observed)
                .unwrap_err()
                .operation,
            "checkout parent replaced"
        );
        // The recheck of a file walks again, though the recheck before it was in the
        // same directory. So it finds the directory that replaced `dir` after the
        // recheck of `dir/a`.
        std::fs::remove_dir_all(root.join("dir")).unwrap();
        std::fs::rename(root.join("old"), root.join("dir")).unwrap();
        let recheck = Pass::begin(&opened, &[]).unwrap();
        recheck.recheck("dir/a", &first.observed).unwrap();
        std::fs::rename(root.join("dir"), root.join("old")).unwrap();
        std::fs::create_dir(root.join("dir")).unwrap();
        std::fs::write(root.join("dir/b"), b"b").unwrap();
        assert_eq!(
            recheck
                .recheck("dir/b", &second.observed)
                .unwrap_err()
                .operation,
            "checkout parent replaced"
        );
        std::fs::write(root.join("dir/b"), b"new b").unwrap();
        // A write forgets the directory, so the next read walks to the new one.
        let pass = Pass::begin(&opened, &[]).unwrap();
        std::fs::write(root.join("dir/a"), b"new a").unwrap();
        assert_eq!(pass.observe("dir/a", limits(), &mut work).unwrap().size, 5);
        std::fs::rename(root.join("dir"), root.join("newer")).unwrap();
        std::fs::rename(root.join("old"), root.join("dir")).unwrap();
        assert_eq!(pass.observe("dir/b", limits(), &mut work).unwrap().size, 5);
        pass.parent_for_write("dir/b", false).unwrap().unwrap();
        assert_eq!(pass.observe("dir/b", limits(), &mut work).unwrap().size, 1);
    }

    /// [`Pass::present`] gives the answer of [`present`]: an entry, no entry, no
    /// directory, and a refusal of a file in the place of a directory.
    /// # Panics
    /// Panics if fixture setup fails, or if the two answers differ.
    #[test]
    fn a_pass_finds_present_paths_as_the_root_does() {
        let temp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(temp.path()).unwrap();
        std::fs::create_dir(root.join("dir")).unwrap();
        std::fs::write(root.join("dir/a"), b"a").unwrap();
        std::fs::write(root.join("top"), b"t").unwrap();
        std::fs::create_dir(root.join("dir/sub")).unwrap();
        let opened = opened(&root);
        let pass = Pass::begin(&opened, &[]).unwrap();
        for (path, found) in [
            ("dir/a", true),
            ("dir/b", false),
            ("dir/sub", true),
            ("top", true),
            ("gone", false),
            ("none/a", false),
            ("top/a", false),
            ("dir/a", true),
        ] {
            assert_eq!(pass.present(path, limits()).unwrap(), found, "{path}");
            assert_eq!(present(&opened, path, limits()).unwrap(), found, "{path}");
        }
        std::os::unix::fs::symlink("dir", root.join("link")).unwrap();
        assert!(pass.present("link/a", limits()).is_err());
        assert!(present(&opened, "link/a", limits()).is_err());
        assert!(pass.present("../a", limits()).is_err());
    }

    /// The final recheck rejects a replaced parent even when a pre-existing hard link preserves the leaf.
    /// # Panics
    /// Panics if fixture setup fails, the unchanged capture is refused or the replaced parent is accepted.
    #[test]
    fn recheck_refuses_replaced_parent_with_same_leaf() {
        let temp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(temp.path()).unwrap();
        std::fs::create_dir(root.join("dir")).unwrap();
        std::fs::create_dir(root.join("spare")).unwrap();
        std::fs::write(root.join("dir/file"), b"same leaf").unwrap();
        std::fs::hard_link(root.join("dir/file"), root.join("spare/file")).unwrap();
        let opened = opened(&root);
        let mut work = crate::storage::content::Budget::new(crate::storage::Limits {
            max_stored_bytes: 128,
            max_output_bytes: 128,
            max_total_stored_bytes: 128,
            max_total_decoded_bytes: 16 << 20,
        })
        .unwrap();
        let captured = capture_budget(&opened, "dir/file", &[], limits(), 1024, &mut work).unwrap();
        assert!(recheck(&opened, "dir/file", &captured, &[], limits()).is_ok());
        let seen = capture_budget(&opened, "dir/file", &[], limits(), 1024, &mut work)
            .unwrap()
            .observed();
        Pass::begin(&opened, &[])
            .unwrap()
            .recheck("dir/file", &seen)
            .unwrap();
        std::fs::rename(root.join("dir"), root.join("saved")).unwrap();
        std::fs::rename(root.join("spare"), root.join("dir")).unwrap();
        let live = File::open(root.join("dir/file")).unwrap();
        assert_eq!(Facts::read(&live).unwrap(), captured.facts);
        assert!(
            recheck(&opened, "dir/file", &captured, &[], limits()).is_err(),
            "accepted changed parent with unchanged leaf"
        );
        assert_eq!(
            Pass::begin(&opened, &[])
                .unwrap()
                .recheck("dir/file", &seen)
                .unwrap_err()
                .operation,
            "checkout parent replaced"
        );
        assert_eq!(std::fs::read(root.join("dir/file")).unwrap(), b"same leaf");
        assert_eq!(
            std::fs::read(root.join("saved/file")).unwrap(),
            b"same leaf"
        );
    }

    /// A parent symlink and a nonblocking FIFO cannot become regular capture descriptors.
    #[test]
    fn parent_symlink_and_special_leaf_are_refused() {
        let temp = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(temp.path()).unwrap();
        let root = base.join("root");
        let outside = base.join("outside");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join("file"), b"outside").unwrap();
        symlink(&outside, root.join("linked")).unwrap();
        let fifo = unix::name(root.join("fifo").as_os_str().as_bytes()).unwrap();
        // SAFETY: the live CString supplies a NUL-terminated path; mkfifo creates only this fixture FIFO.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        let opened = opened(&root);
        assert!(capture(&opened, "linked/file", &[], limits(), 1024).is_err());
        let error = capture(&opened, "fifo", &[], limits(), 1024).err().unwrap();
        assert_eq!(error.operation, "expected regular checkout leaf");
        assert_eq!(std::fs::read(outside.join("file")).unwrap(), b"outside");
        assert!(
            std::fs::symlink_metadata(root.join("linked"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }

    /// Actual retained rollback journal paths and hardlinks reach private inode protection.
    /// This bypasses producer write-lock acquisition so lock refusal cannot satisfy the control.
    #[tokio::test]
    async fn live_rollback_journal_and_hardlink_are_protected() {
        let temp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(temp.path()).unwrap();
        let path = root.join("repo");
        std::fs::write(&path, b"").unwrap();
        let identity = crate::storage::FileIdentity::from_metadata(
            &path,
            false,
            &std::fs::metadata(&path).unwrap(),
        )
        .unwrap();
        let db = libsql::Builder::new_local(&path).build().await.unwrap();
        let connection = db.connect().unwrap();
        let mut mode = connection
            .query("PRAGMA journal_mode=DELETE", ())
            .await
            .unwrap();
        assert_eq!(
            mode.next()
                .await
                .unwrap()
                .unwrap()
                .get::<String>(0)
                .unwrap()
                .to_ascii_lowercase(),
            "delete"
        );
        drop(mode);
        connection
            .execute("CREATE TABLE fixture(value BLOB)", ())
            .await
            .unwrap();
        connection
            .execute("INSERT INTO fixture VALUES(zeroblob(8192))", ())
            .await
            .unwrap();
        connection.execute("BEGIN IMMEDIATE", ()).await.unwrap();
        connection
            .execute("UPDATE fixture SET value=randomblob(8192)", ())
            .await
            .unwrap();
        let journal = root.join("repo-journal");
        assert!(std::fs::metadata(&journal).unwrap().len() > 0);
        std::fs::hard_link(&journal, root.join("journal-alias")).unwrap();
        let before = std::fs::read(&journal).unwrap();
        let names = identity.protected_paths().unwrap();
        let protected: Vec<&Path> = names.iter().map(PathBuf::as_path).collect();
        let opened = opened(&root);
        for name in ["repo-journal", "journal-alias"] {
            let error = capture(&opened, name, &protected, limits(), 1048576)
                .err()
                .unwrap();
            assert_eq!(error.operation, "selected repository path is reserved");
        }
        assert_eq!(std::fs::read(&journal).unwrap(), before);
        connection.execute("ROLLBACK", ()).await.unwrap();
    }
    /// A pass observes a file without its bytes, and refuses what a capture refuses: a
    /// protected leaf, a special file, exhausted work and a replaced root. A protected
    /// path whose metadata fails refuses the pass when it begins.
    /// # Panics
    /// Panics if a pass accepts a refused leaf or a replaced root.
    #[test]
    fn a_pass_observes_without_reading_and_refuses_what_a_capture_refuses() {
        let temp = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(temp.path()).unwrap();
        let root = base.join("root");
        std::fs::create_dir_all(root.join("dir")).unwrap();
        std::fs::write(root.join("dir/file"), b"twelve bytes").unwrap();
        std::fs::write(root.join("db"), b"database").unwrap();
        std::fs::set_permissions(
            root.join("dir/file"),
            std::fs::Permissions::from_mode(0o700),
        )
        .unwrap();
        let opened = opened(&root);
        let budget = |decoded| {
            crate::storage::content::Budget::new(crate::storage::Limits {
                max_stored_bytes: 128,
                max_output_bytes: 128,
                max_total_stored_bytes: 128,
                max_total_decoded_bytes: decoded,
            })
            .unwrap()
        };
        let mut work = budget(16 << 20);
        let pass = Pass::begin(&opened, &[]).unwrap();
        let charged = work.decoded();
        let stat = pass.observe("dir/file", limits(), &mut work).unwrap();
        // The charge is the traversal alone, with no byte of the file.
        assert_eq!(
            work.decoded() - charged,
            opened.capture_work_bytes("dir/file", 0).unwrap() as u64
        );
        let meta = std::fs::metadata(root.join("dir/file")).unwrap();
        assert_eq!((stat.size, stat.mtime, stat.mode), (12, meta.mtime(), 1));
        pass.recheck("dir/file", &stat.observed).unwrap();
        // A pass that protects the database refuses it, and refuses it at the recheck.
        let seen = pass.observe("db", limits(), &mut work).unwrap();
        let db = root.join("db");
        let guarded = Pass::begin(&opened, &[&db]).unwrap();
        for error in [
            guarded.observe("db", limits(), &mut work).err().unwrap(),
            guarded.recheck("db", &seen.observed).unwrap_err(),
        ] {
            assert_eq!(error.operation, "selected repository path is reserved");
        }
        let unreadable = root.join("db/impossible-child");
        assert_eq!(
            Pass::begin(&opened, &[&unreadable])
                .err()
                .unwrap()
                .operation,
            "tracking protected metadata"
        );
        assert!(pass.observe("dir", limits(), &mut work).is_err());
        assert!(pass.observe("../db", limits(), &mut work).is_err());
        assert!(pass.observe("dir/file", limits(), &mut budget(1)).is_err());
        pass.finish().unwrap();
        // A root that the registered path no longer names refuses the end of a pass
        // and the next pass.
        let pass = Pass::begin(&opened, &[]).unwrap();
        std::fs::rename(&root, base.join("moved")).unwrap();
        std::fs::create_dir(&root).unwrap();
        assert_eq!(
            pass.finish().unwrap_err().operation,
            "registered root or ancestor replaced"
        );
        assert!(Pass::begin(&opened, &[]).is_err());
        assert_eq!(
            std::fs::read(base.join("moved/dir/file")).unwrap(),
            b"twelve bytes"
        );
    }

    /// A guarded pass identifies the database, its sidecars and the locator by device and
    /// inode, with no protected paths given. A capture, an observation, a recheck and a
    /// walk each refuse a hard link to one of these files:
    ///
    /// - the database or its WAL
    /// - a shared-memory file that appears during the pass
    /// - a journal that appears and goes away
    /// - the locator
    ///
    /// An ordinary file passes. When the directory of the database then
    /// moves away, every read of the pass refuses the command.
    /// # Panics
    /// Panics if a pass accepts an alias of a protected file or a moved directory, or
    /// refuses an ordinary file.
    #[test]
    fn a_guarded_pass_refuses_aliases_whatever_the_paths_say() {
        let temp = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(temp.path()).unwrap();
        let directory = base.join("dbdir");
        let root = base.join("root");
        std::fs::create_dir_all(root.join(".gossil")).unwrap();
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("repo"), b"database bytes").unwrap();
        std::fs::write(directory.join("repo-wal"), b"wal bytes").unwrap();
        std::fs::write(root.join(".gossil/checkout.json"), b"{}").unwrap();
        std::fs::write(root.join("ordinary"), b"ordinary").unwrap();
        let database = std::fs::metadata(directory.join("repo")).unwrap();
        let folder = std::fs::metadata(&directory).unwrap();
        let opened = opened(&root);
        let guard = Guard::new(
            &directory.join("repo"),
            (database.dev(), database.ino()),
            (folder.dev(), folder.ino()),
            &opened,
        )
        .unwrap();
        let protected: Vec<&Path> = Vec::new();
        let moved = directory.clone();
        for (source, alias) in [
            (moved.join("repo"), "db-alias"),
            (moved.join("repo-wal"), "wal-alias"),
            (root.join(".gossil/checkout.json"), "locator-alias"),
        ] {
            std::fs::hard_link(source, root.join(alias)).unwrap();
        }
        let mut work = crate::storage::content::Budget::new(crate::storage::Limits {
            max_stored_bytes: 128,
            max_output_bytes: 128,
            max_total_stored_bytes: 128,
            // Each lookup charges each directory of the root path, so the work must not
            // depend on the depth of the temporary folder.
            max_total_decoded_bytes: u64::MAX,
        })
        .unwrap();
        let pass = Pass::guarded(&opened, &protected, &guard).unwrap();
        // Sidecars that appear during the pass.
        std::fs::write(moved.join("repo-shm"), b"shm bytes").unwrap();
        std::fs::hard_link(moved.join("repo-shm"), root.join("shm-alias")).unwrap();
        std::fs::write(moved.join("repo-journal"), b"journal bytes").unwrap();
        std::fs::hard_link(moved.join("repo-journal"), root.join("journal-alias")).unwrap();
        let reserved = "selected repository path is reserved";
        // The check comes before the read. With a ceiling below the size of the
        // database, a read first would refuse the size instead.
        assert_eq!(
            pass.capture("db-alias", &protected, limits(), 0, &mut work)
                .err()
                .unwrap()
                .operation,
            reserved
        );
        let aliases = [
            "db-alias",
            "wal-alias",
            "shm-alias",
            "journal-alias",
            "locator-alias",
        ];
        for alias in aliases {
            let error = pass
                .capture(alias, &protected, limits(), 1024, &mut work)
                .err()
                .unwrap();
            assert_eq!(error.operation, reserved, "{alias}");
        }
        // A journal that goes away stays protected for the rest of the pass.
        std::fs::remove_file(moved.join("repo-journal")).unwrap();
        for alias in aliases {
            let error = pass.observe(alias, limits(), &mut work).err().unwrap();
            assert_eq!(error.operation, reserved, "{alias}");
        }
        let (files, _) = walked(&pass, "", &rules(false, "", ""));
        assert_eq!(files, ["ordinary"]);
        let seen = pass.observe("ordinary", limits(), &mut work).unwrap();
        pass.recheck("ordinary", &seen.observed).unwrap();
        let captured = pass
            .capture("ordinary", &protected, limits(), 1024, &mut work)
            .unwrap();
        assert_eq!(captured.bytes, b"ordinary");
        // A file that becomes an alias after its observation is refused at the recheck.
        let seen = Pass::begin(&opened, &[])
            .unwrap()
            .observe("db-alias", limits(), &mut work)
            .unwrap();
        assert_eq!(
            pass.recheck("db-alias", &seen.observed)
                .unwrap_err()
                .operation,
            reserved
        );
        pass.finish().unwrap();
        // A fresh pass with the same guard still identifies the database, but no longer
        // the journal that went away before it began.
        let fresh = Pass::guarded(&opened, &protected, &guard).unwrap();
        assert_eq!(
            fresh
                .observe("db-alias", limits(), &mut work)
                .err()
                .unwrap()
                .operation,
            reserved
        );
        assert!(fresh.observe("journal-alias", limits(), &mut work).is_ok());
        // The directory moves away, and an empty one takes its name. An ordinary file
        // has one name outside the held directories, so it is no protected file and
        // the pass opens it with no check. A hard link to the database makes the pass
        // check, and the check refuses the changed directory, as does the end of the
        // pass.
        std::fs::rename(&directory, base.join("moved")).unwrap();
        std::fs::create_dir(&directory).unwrap();
        fresh.observe("ordinary", limits(), &mut work).unwrap();
        assert_eq!(
            fresh
                .observe("db-alias", limits(), &mut work)
                .err()
                .unwrap()
                .operation,
            CHANGED
        );
        assert_eq!(fresh.finish().unwrap_err().operation, CHANGED);
        assert_eq!(
            std::fs::read(base.join("moved/repo")).unwrap(),
            b"database bytes"
        );
    }

    /// A guard refuses a directory other than the one that the store opened, even when
    /// that directory holds a hard link to the database. It also refuses a directory
    /// that does not hold the database at its name, and a path with no name. Then,
    /// after the guard opens, its check refuses each protected object that changes: the
    /// path of the directory of the database, the database, the `.gossil` directory and
    /// the locator. A checkout with no `.gossil` directory, or with a symlink in its
    /// place, has no locator to protect, and a `.gossil` that cannot be opened refuses
    /// the guard.
    /// # Panics
    /// Panics if a guard accepts a wrong or changed object, or refuses a checkout with
    /// no locator.
    #[test]
    fn a_guard_requires_the_directory_of_the_database() {
        let temp = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(temp.path()).unwrap();
        let root = base.join("root");
        let dir = base.join("dbdir");
        std::fs::create_dir_all(root.join(".gossil")).unwrap();
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(root.join(".gossil/checkout.json"), b"{}").unwrap();
        std::fs::write(dir.join("repo"), b"database").unwrap();
        std::fs::write(dir.join("other"), b"other").unwrap();
        let other = std::fs::metadata(dir.join("other")).unwrap();
        let folder = std::fs::metadata(&dir).unwrap();
        let folder = (folder.dev(), folder.ino());
        let opened = opened(&root);
        let wrong = (other.dev(), other.ino());
        for path in [dir.join("repo"), dir.join("absent")] {
            assert_eq!(
                Guard::new(&path, wrong, folder, &opened)
                    .err()
                    .unwrap()
                    .operation,
                CHANGED
            );
        }
        assert_eq!(
            Guard::new(Path::new("/"), wrong, folder, &opened)
                .err()
                .unwrap()
                .operation,
            "repository database has no directory"
        );
        assert_eq!(
            Guard::new(&base.join("missing/repo"), wrong, folder, &opened)
                .err()
                .unwrap()
                .operation,
            "repository directory cannot be opened"
        );
        let database = std::fs::metadata(dir.join("repo")).unwrap();
        let identity = (database.dev(), database.ino());
        // A new directory of the same name with a hard link to the database is not
        // the directory that the store opened.
        let moved = base.join("moved");
        std::fs::create_dir(&moved).unwrap();
        std::fs::hard_link(dir.join("repo"), moved.join("repo")).unwrap();
        assert_eq!(
            Guard::new(&moved.join("repo"), identity, folder, &opened)
                .err()
                .unwrap()
                .operation,
            CHANGED
        );
        std::fs::remove_file(moved.join("repo")).unwrap();
        std::fs::remove_dir(&moved).unwrap();
        let guard = Guard::new(&dir.join("repo"), identity, folder, &opened).unwrap();
        let locator = std::fs::metadata(root.join(".gossil/checkout.json")).unwrap();
        assert_eq!(
            guard.check(&opened).unwrap(),
            [identity, (locator.dev(), locator.ino())]
        );
        // Each change of a protected object refuses the check, and the check passes
        // again once the object is back.
        let swaps: [(PathBuf, PathBuf); 4] = [
            (dir.clone(), moved.clone()),
            (dir.join("repo"), dir.join("saved")),
            (root.join(".gossil"), base.join("old-gossil")),
            (
                root.join(".gossil/checkout.json"),
                root.join(".gossil/saved"),
            ),
        ];
        for (from, to) in &swaps {
            std::fs::rename(from, to).unwrap();
            if from.ends_with(".gossil") {
                std::fs::create_dir(from).unwrap();
                std::fs::write(from.join("checkout.json"), b"{}").unwrap();
            } else if from.extension().is_none() && from.ends_with("dbdir") {
                std::fs::create_dir(from).unwrap();
            } else {
                std::fs::write(from, b"replacement").unwrap();
            }
            assert_eq!(
                guard.check(&opened).unwrap_err().operation,
                CHANGED,
                "{from:?}"
            );
            if from.is_dir() {
                std::fs::remove_dir_all(from).unwrap();
            } else {
                std::fs::remove_file(from).unwrap();
            }
            std::fs::rename(to, from).unwrap();
            guard.check(&opened).unwrap();
        }
        // A removed locator is a changed one.
        std::fs::rename(
            root.join(".gossil/checkout.json"),
            root.join(".gossil/saved"),
        )
        .unwrap();
        assert_eq!(guard.check(&opened).unwrap_err().operation, CHANGED);
        std::fs::rename(
            root.join(".gossil/saved"),
            root.join(".gossil/checkout.json"),
        )
        .unwrap();
        guard.check(&opened).unwrap();
        // A `.gossil` with search permission and no read permission works, as up to
        // 0.28.0.
        std::fs::set_permissions(root.join(".gossil"), std::fs::Permissions::from_mode(0o300))
            .unwrap();
        let searched = Guard::new(&dir.join("repo"), identity, folder, &opened);
        std::fs::set_permissions(root.join(".gossil"), std::fs::Permissions::from_mode(0o700))
            .unwrap();
        assert_eq!(
            searched.unwrap().check(&opened).unwrap(),
            [identity, (locator.dev(), locator.ino())]
        );
        std::fs::remove_dir_all(root.join(".gossil")).unwrap();
        let guard = Guard::new(&dir.join("repo"), identity, folder, &opened).unwrap();
        assert!(guard.gossil.is_none());
        // A `.gossil` that appears after a guard found none is a changed one.
        std::fs::create_dir(root.join(".gossil")).unwrap();
        assert_eq!(guard.check(&opened).unwrap_err().operation, CHANGED);
        // A `.gossil` that cannot be searched refuses the guard. Root searches every
        // directory, so the step runs only for another user.
        for _ in 0..runs_unless_root() {
            std::fs::set_permissions(root.join(".gossil"), std::fs::Permissions::from_mode(0o000))
                .unwrap();
            let refused = Guard::new(&dir.join("repo"), identity, folder, &opened);
            std::fs::set_permissions(root.join(".gossil"), std::fs::Permissions::from_mode(0o700))
                .unwrap();
            assert_eq!(
                refused.err().unwrap().operation,
                "the .gossil directory of the checkout cannot be searched"
            );
        }
        // A regular file or a symlink named `.gossil` holds no locator.
        std::fs::remove_dir(root.join(".gossil")).unwrap();
        std::fs::write(root.join(".gossil"), b"a file").unwrap();
        assert!(opened.locator_directory().unwrap().is_none());
        let guard = Guard::new(&dir.join("repo"), identity, folder, &opened).unwrap();
        assert!(guard.gossil.is_none());
        assert_eq!(guard.check(&opened).unwrap(), [identity]);
        std::fs::remove_file(root.join(".gossil")).unwrap();
        symlink(&base, root.join(".gossil")).unwrap();
        let guard = Guard::new(&dir.join("repo"), identity, folder, &opened).unwrap();
        assert!(guard.gossil.is_none());
        assert_eq!(guard.check(&opened).unwrap(), [identity]);
    }

    /// Give the number of times to run a step that a denied permission must refuse:
    /// once for a user other than root, and never for root, which searches and reads
    /// every directory.
    /// # Returns
    /// 1, or 0 for root.
    fn runs_unless_root() -> usize {
        // SAFETY: geteuid reads the effective user of the process and cannot fail.
        usize::from(unsafe { libc::geteuid() } != 0)
    }

    /// A lookup that fails for a reason other than an absent entry refuses the command:
    /// a root that cannot be searched for `.gossil`, and a directory of the database
    /// that cannot be searched for the database. Root searches every directory, so the
    /// test does nothing as root.
    /// # Panics
    /// Panics if a failed lookup is taken for an absent entry.
    #[test]
    fn a_failed_lookup_of_the_guard_refuses() {
        for _ in 0..runs_unless_root() {
            failed_lookups();
        }
    }

    /// Run the steps of [`a_failed_lookup_of_the_guard_refuses`].
    /// # Panics
    /// Panics if a failed lookup is taken for an absent entry.
    fn failed_lookups() {
        let temp = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(temp.path()).unwrap();
        let root = base.join("root");
        let dir = base.join("dbdir");
        std::fs::create_dir_all(root.join(".gossil")).unwrap();
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("repo"), b"database").unwrap();
        let database = std::fs::metadata(dir.join("repo")).unwrap();
        let folder = std::fs::metadata(&dir).unwrap();
        let (identity, folder) = (
            (database.dev(), database.ino()),
            (folder.dev(), folder.ino()),
        );
        let opened = opened(&root);
        let syscall = "checkout filesystem syscall failed";
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o600)).unwrap();
        let locator = opened.locator_directory().map(|_| ());
        let guard = Guard::new(&dir.join("repo"), identity, folder, &opened).map(|_| ());
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(locator.unwrap_err().operation, syscall);
        assert_eq!(guard.unwrap_err().operation, syscall);
        let guard = Guard::new(&dir.join("repo"), identity, folder, &opened).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o600)).unwrap();
        let checked = guard.check(&opened).map(|_| ());
        let fresh = Guard::new(&dir.join("repo"), identity, folder, &opened).map(|_| ());
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(checked.unwrap_err().operation, syscall);
        assert_eq!(fresh.unwrap_err().operation, syscall);
    }

    /// Build a guard of a fixture: a database in `dbdir` and a checkout `root` with a
    /// locator.
    /// # Arguments
    /// * `base` - The canonical folder of the fixture.
    /// # Returns
    /// The held root and the guard.
    fn fixture_guard(base: &Path) -> (OpenedRoot, Guard) {
        let (root, dir) = (base.join("root"), base.join("dbdir"));
        std::fs::create_dir_all(root.join(".gossil")).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(root.join(".gossil/checkout.json"), b"{}").unwrap();
        std::fs::write(dir.join("repo"), b"database").unwrap();
        let database = std::fs::metadata(dir.join("repo")).unwrap();
        let folder = std::fs::metadata(&dir).unwrap();
        let opened = opened(&root);
        let guard = Guard::new(
            &dir.join("repo"),
            (database.dev(), database.ino()),
            (folder.dev(), folder.ino()),
            &opened,
        )
        .unwrap();
        (opened, guard)
    }

    /// A pass checks the guard before a file only when the file could be protected:
    /// a second name, a name in a held directory, or a known identity, on the device
    /// of a held directory, of the database or of the locator. Any other file has its
    /// checkout name as its only name.
    /// # Panics
    /// Panics if the rule skips the check of a file that could be protected, or checks
    /// an ordinary file.
    #[test]
    fn the_guard_checks_only_a_file_that_could_be_protected() {
        let temp = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(temp.path()).unwrap();
        let (opened, guard) = fixture_guard(&base);
        let held = guard.directory_identity;
        let gossil = guard.gossil_identity.unwrap();
        let root = opened.identity();
        let device = held.0;
        let file = (device, u64::MAX);
        // An ordinary file: one name, at the root, unknown.
        assert!(!guard.suspect(file, 1, root, false));
        for (links, parent, known) in [
            (2, root, false),
            (0, root, false),
            (1, held, false),
            (1, gossil, false),
            (1, root, true),
        ] {
            assert!(
                guard.suspect(file, links, parent, known),
                "{links} {parent:?}"
            );
        }
        // A file on another device than the held directories, the database and the
        // locator is never protected. The root, the database directory, the database
        // and the locator share the device of the fixture.
        assert_eq!(gossil.0, device);
        let other = (device.wrapping_add(1), u64::MAX);
        assert!(!guard.suspect(other, 2, held, true));
        // With no `.gossil`, only the devices of the database directory and of the
        // database count.
        std::fs::remove_dir_all(base.join("root/.gossil")).unwrap();
        let bare = Guard::new(
            &base.join("dbdir/repo"),
            guard.database,
            guard.directory_identity,
            &opened,
        )
        .unwrap();
        assert!(bare.suspect(file, 2, root, false));
        assert!(!bare.suspect(other, 2, held, true));
        // An overlay mount shows a file on the device of its layer, so the devices of
        // the database and of the locator count too.
        let mut overlay = bare;
        overlay.database.0 = other.0;
        assert!(overlay.suspect(other, 2, held, true));
        overlay.database.0 = device;
        overlay.locator = Some((other.0, 1));
        assert!(overlay.suspect(other, 2, held, true));
    }

    /// A protected file that first appears during a pass is refused at the first call
    /// that meets it, whether that is an observation, a walk or a capture. The test
    /// meets each sidecar first through one call, so only the number of names of the
    /// file, or the directory that holds it, can make the pass check the guard.
    /// # Panics
    /// Panics if a call accepts a sidecar that appeared during the pass.
    #[test]
    fn a_sidecar_that_appears_during_a_pass_is_refused_at_each_call_site() {
        let reserved = "selected repository path is reserved";
        let mut work = crate::storage::content::Budget::new(crate::storage::Limits {
            max_stored_bytes: 128,
            max_output_bytes: 128,
            max_total_stored_bytes: 128,
            // Each lookup charges each directory of the root path, so the work must not
            // depend on the depth of the temporary folder.
            max_total_decoded_bytes: u64::MAX,
        })
        .unwrap();
        // A hard link in the checkout to a sidecar: only its two names make it suspect.
        let temp = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(temp.path()).unwrap();
        let (opened, guard) = fixture_guard(&base);
        let (root, dir) = (base.join("root"), base.join("dbdir"));
        for (sidecar, call) in [("repo-shm", 0), ("repo-wal", 1), ("repo-journal", 2)] {
            let pass = Pass::guarded(&opened, &[], &guard).unwrap();
            std::fs::write(dir.join(sidecar), b"sidecar").unwrap();
            std::fs::hard_link(dir.join(sidecar), root.join("alias")).unwrap();
            match call {
                0 => assert_eq!(
                    pass.observe("alias", limits(), &mut work)
                        .err()
                        .unwrap()
                        .operation,
                    reserved
                ),
                1 => assert_eq!(
                    walked(&pass, "", &rules(false, "", "")).0,
                    Vec::<String>::new()
                ),
                _ => assert_eq!(
                    pass.capture("alias", &[], limits(), 1024, &mut work)
                        .err()
                        .unwrap()
                        .operation,
                    reserved
                ),
            }
            std::fs::remove_file(root.join("alias")).unwrap();
            std::fs::remove_file(dir.join(sidecar)).unwrap();
        }
        // A checkout whose root is the directory of the database: a sidecar has one
        // name, so only the directory that holds it makes it suspect.
        let temp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(temp.path()).unwrap();
        std::fs::create_dir(root.join(".gossil")).unwrap();
        std::fs::write(root.join(".gossil/checkout.json"), b"{}").unwrap();
        std::fs::write(root.join("repo"), b"database").unwrap();
        let database = std::fs::metadata(root.join("repo")).unwrap();
        let folder = std::fs::metadata(&root).unwrap();
        let inner = super::tests::opened(&root);
        let guard = Guard::new(
            &root.join("repo"),
            (database.dev(), database.ino()),
            (folder.dev(), folder.ino()),
            &inner,
        )
        .unwrap();
        for (sidecar, call) in [("repo-shm", 0), ("repo-wal", 1), ("repo-journal", 2)] {
            let pass = Pass::guarded(&inner, &[], &guard).unwrap();
            std::fs::write(root.join(sidecar), b"sidecar").unwrap();
            match call {
                0 => assert_eq!(
                    pass.observe(sidecar, limits(), &mut work)
                        .err()
                        .unwrap()
                        .operation,
                    reserved
                ),
                // The pattern leaves out the database, whose known identity would
                // make the walk check the guard before it meets the sidecar.
                1 => assert_eq!(
                    walked(&pass, "", &rules(false, "repo", "")).0,
                    Vec::<String>::new()
                ),
                _ => assert_eq!(
                    pass.capture(sidecar, &[], limits(), 1024, &mut work)
                        .err()
                        .unwrap()
                        .operation,
                    reserved
                ),
            }
            std::fs::remove_file(root.join(sidecar)).unwrap();
        }
    }

    /// A guarded pass charges each file the lookups of a full check, whether or not it
    /// runs the check: the protected identities that it knows, each sidecar, the
    /// database, its directory, the `.gossil` entry and the locator.
    /// # Panics
    /// Panics if a capture or an observation charges another amount.
    #[test]
    fn a_guarded_pass_charges_the_lookups_of_a_full_check() {
        let temp = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(temp.path()).unwrap();
        let (opened, guard) = fixture_guard(&base);
        std::fs::write(base.join("root/file"), b"bytes").unwrap();
        let mut work = crate::storage::content::Budget::new(crate::storage::Limits {
            max_stored_bytes: 128,
            max_output_bytes: 128,
            max_total_stored_bytes: 128,
            max_total_decoded_bytes: 16 << 20,
        })
        .unwrap();
        let dbpath = base.join("dbdir/repo");
        let protected: Vec<&Path> = vec![&dbpath];
        let pass = Pass::guarded(&opened, &protected, &guard).unwrap();
        // The pass knows the database twice, by path and by the guard, and the locator.
        let known = pass.protected.borrow().len();
        assert_eq!(known, 3);
        assert_eq!(pass.lookups(), SIDECARS.len() + 4);
        let before = work.decoded();
        pass.observe("file", limits(), &mut work).unwrap();
        assert_eq!(
            work.decoded() - before,
            opened.capture_work_bytes("file", known + 7).unwrap() as u64
        );
        let before = work.decoded();
        pass.capture("file", &protected, limits(), 1024, &mut work)
            .unwrap();
        // The read of the file adds its bytes twice and its read buffer.
        assert_eq!(
            work.decoded() - before,
            opened.capture_work_bytes("file", 1 + 7).unwrap() as u64 + 5 * 2 + 6
        );
        let bare = Pass::begin(&opened, &protected).unwrap();
        assert_eq!(bare.lookups(), 0);
    }

    /// Build the rules of a walk from pattern lists.
    /// # Arguments
    /// * `dotfiles` - Whether dot files are walked.
    /// * `ignore` - The ignore list.
    /// * `clean` - The clean list.
    /// # Returns
    /// The rules.
    fn rules(dotfiles: bool, ignore: &str, clean: &str) -> WalkRules<'static> {
        let limits = crate::glob::Limits {
            list_bytes: 1024,
            candidate_bytes: 4097,
            patterns: 64,
            expression_bytes: 4096,
        };
        WalkRules {
            dotfiles,
            ignore: crate::glob::glob_create(Some(ignore.as_bytes()), limits).unwrap(),
            clean: crate::glob::glob_create(Some(clean.as_bytes()), limits).unwrap(),
            claims: None,
        }
    }

    /// The rule of the walk gives, for a path with no working file, the first folder or
    /// the path that it leaves out, as the walk meets them from the root down.
    #[test]
    fn skips_tries_each_folder_from_the_root_and_then_the_path() {
        let plain = rules(false, "*.o,gen/,out", "*.tmp");
        let skip = |rules: &WalkRules, path: &'static str| rules.skips(path, limits()).unwrap();
        assert_eq!(skip(&plain, "src/a.rs"), None);
        assert_eq!(skip(&plain, ".env"), Some((".env", Left::Dot)));
        assert_eq!(
            skip(&plain, "src/.cache/k"),
            Some(("src/.cache", Left::Dot))
        );
        assert_eq!(skip(&plain, "src/a.o"), Some(("src/a.o", Left::Ignore)));
        // A folder matches with a final `/` too, and a working file only as it is.
        assert_eq!(skip(&plain, "gen/x.rs"), Some(("gen", Left::Ignore)));
        assert_eq!(skip(&plain, "gen"), None);
        assert_eq!(skip(&plain, "out/x"), Some(("out", Left::Ignore)));
        assert_eq!(skip(&plain, "src/t.tmp"), Some(("src/t.tmp", Left::Clean)));
        // The dot-file rule comes before the patterns.
        assert_eq!(skip(&plain, ".a.o"), Some((".a.o", Left::Dot)));
        let dots = rules(true, "", "");
        assert_eq!(skip(&dots, "src/.cache/k"), None);
        // A path over the ceiling of a path is never matched.
        let long: &'static str = Box::leak(format!("{}.o", "a".repeat(4096)).into_boxed_str());
        assert_eq!(skip(&plain, long), None);
        // The name of a working file is tried last, whatever the settings say: a name
        // that Fossil reserves, `.fos` only at the root, and a copy of gos v backup.
        let backup = "repo.fossil.before-restore-20270101T000000Z";
        assert_eq!(skip(&dots, ".fos"), Some((".fos", Left::Reserved)));
        assert_eq!(skip(&dots, "src/.fos"), None);
        assert_eq!(skip(&dots, backup), Some((backup, Left::Backup)));
        assert_eq!(
            skip(&dots, "src/.restore-12-34-wal"),
            Some(("src/.restore-12-34-wal", Left::Backup))
        );
        // A folder of such a name is walked, as the walk enters it.
        assert_eq!(skip(&dots, "_FOSSIL_/x"), None);
        // The dot-file rule and the patterns come first, as in the walk.
        assert_eq!(skip(&plain, ".fos"), Some((".fos", Left::Dot)));
        let ignored = rules(true, "*Z", "");
        assert_eq!(skip(&ignored, backup), Some((backup, Left::Ignore)));
        // The walk never enters a folder `.gossil`, in any letter case.
        assert_eq!(
            skip(&dots, "src/.GOSSIL/x"),
            Some(("src/.GOSSIL", Left::Gossil))
        );
        assert_eq!(skip(&dots, "src/.gossil"), None);
        // No add takes such a path, whichever rule the walk meets first.
        for path in [
            ".fos",
            "src/.restore-12-34",
            backup,
            "src/.gossil/x",
            ".Gossil/a/b",
        ] {
            assert!(never_added(path), "{path}");
        }
        for path in ["src/.fos", "src/.gossil", ".env", "a/b"] {
            assert!(!never_added(path), "{path}");
        }
    }

    /// Walk a directory of a pass and sort what it found.
    /// # Arguments
    /// * `pass` - The pass.
    /// * `start` - The start directory.
    /// * `rules` - The rules.
    /// # Returns
    /// The files and the skipped entries, each in path order.
    fn walked(pass: &Pass<'_>, start: &str, rules: &WalkRules) -> (Vec<String>, Vec<String>) {
        let mut work = crate::storage::content::Budget::new(crate::storage::Limits {
            max_stored_bytes: 128,
            max_output_bytes: 128,
            max_total_stored_bytes: 128,
            max_total_decoded_bytes: 16 << 20,
        })
        .unwrap();
        let mut found = Vec::new();
        pass.walk(start, rules, limits(), &mut work, &mut found)
            .unwrap();
        let (mut files, mut skipped) = (Vec::new(), Vec::new());
        for entry in found {
            match entry {
                Found::File(path) => files.push(path),
                Found::Skipped(path, reason, _) => skipped.push(format!("{path}: {reason}")),
                Found::Claimed(path, _, folder, compartment, pattern) => skipped.push(format!(
                    "{path}: claimed {folder} by {compartment:?} with {pattern}"
                )),
            }
        }
        files.sort();
        skipped.sort();
        (files, skipped)
    }

    /// A walk follows `fossil add DIR`: it leaves out dot files unless asked, ignored
    /// and clean paths, ignored directories, Fossil's checkout database names, the
    /// protected database, the `.gossil` directory, nested checkouts and special
    /// files, and reports each symlink and each name that is not UTF-8.
    /// # Panics
    /// Panics if the walk finds another set of files or of skipped entries.
    #[test]
    fn a_walk_follows_fossil_add_of_a_directory() {
        use std::os::unix::ffi::OsStrExt;
        let temp = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(temp.path()).unwrap();
        let root = base.join("root");
        for dir in [
            "d/sub/deep",
            "d/back\\dir",
            "d/.hid",
            "d/skip",
            "d/nested/.gossil",
            "d/fossil",
            "d/fossil2",
            "d/fos",
            "d/linked",
            "d/dangling",
            "d/loop",
            "d/notdir",
            "d/dirdb/_FOSSIL_",
            "d/gfile",
            "d/sub/.GoSsIl",
            ".gossil",
            ".GOSSIL",
            ".git",
            "outside",
        ] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        for file in [
            "d/a",
            "d/B",
            "d/sub/b",
            "d/sub/deep/c",
            "d/.dot",
            "d/.hid/x",
            "d/skip/s",
            "d/x.o",
            "d/x.tmp",
            "d/back\\slash",
            "d/back\\dir/inner",
            "d/_FOSSIL_",
            "d/sub/.fslckout-wal",
            "d/sub/a_FOSSIL_-journal",
            "d/nested/n",
            "d/fossil/f",
            "d/fossil2/f",
            "d/fos/f",
            "d/linked/f",
            "d/dangling/f",
            "d/loop/f",
            "d/notdir/f",
            "d/dirdb/f",
            "d/gfile/.gossil",
            "d/nested/.gossil/locator",
            "d/sub/.GoSsIl/locator",
            ".gossil/locator",
            ".GOSSIL/locator",
            ".git/config",
            ".fos",
            "top",
            "outside/o",
            "repo",
        ] {
            std::fs::write(root.join(file), file.as_bytes()).unwrap();
        }
        // A Fossil checkout database of at least 1,024 bytes marks a nested checkout.
        std::fs::write(root.join("d/fossil/.fslckout"), vec![0u8; 1024]).unwrap();
        std::fs::write(root.join("d/fossil2/_FOSSIL_"), vec![0u8; 1024]).unwrap();
        std::fs::write(root.join("d/fos/.fos"), vec![0u8; 1024]).unwrap();
        // As in Fossil, a symlink to such a database marks a checkout too, and a
        // symlink that leads nowhere does not.
        std::fs::write(base.join("db"), vec![0u8; 1024]).unwrap();
        symlink("../../../db", root.join("d/linked/_FOSSIL_")).unwrap();
        symlink("../../../absent", root.join("d/dangling/_FOSSIL_")).unwrap();
        // A symlink loop, or a target below a file, fails its lookup and so does not
        // count either.
        symlink("_FOSSIL_", root.join("d/loop/_FOSSIL_")).unwrap();
        symlink("../a/x", root.join("d/notdir/_FOSSIL_")).unwrap();
        // A directory `_FOSSIL_` of at least 1,024 bytes counts, as in Fossil.
        for index in 0..80 {
            let name = format!("{index:0>60}");
            std::fs::write(root.join("d/dirdb/_FOSSIL_").join(name), b"x").unwrap();
        }
        assert!(
            std::fs::metadata(root.join("d/dirdb/_FOSSIL_"))
                .unwrap()
                .len()
                >= 1024
        );
        // A smaller file of that name does not, as in Fossil.
        std::fs::write(root.join("d/sub/deep/_FOSSIL_"), b"small").unwrap();
        symlink("../outside", root.join("d/linkdir")).unwrap();
        symlink("a", root.join("d/linkfile")).unwrap();
        std::fs::hard_link(root.join("repo"), root.join("d/repo-alias")).unwrap();
        let fifo = unix::name(root.join("d/fifo").as_os_str().as_bytes()).unwrap();
        // SAFETY: the live CString supplies a NUL-terminated path; mkfifo creates only this fixture FIFO.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        std::fs::write(root.join(std::ffi::OsStr::from_bytes(b"d/bad-\xff")), b"x").unwrap();
        // A pattern leaves out a name that is not UTF-8 with no report.
        std::fs::write(
            root.join(std::ffi::OsStr::from_bytes(b"d/bad-\xff.o")),
            b"x",
        )
        .unwrap();
        // A pattern with a final `/` leaves out a directory with no report, even one
        // whose name is not UTF-8 or that Gossil does not track.
        for dir in [&b"d/\xff-ign"[..], b"d/b\\s-ign"] {
            let dir = root.join(std::ffi::OsStr::from_bytes(dir));
            std::fs::create_dir(&dir).unwrap();
            std::fs::write(dir.join("inner"), b"x").unwrap();
        }
        let opened = opened(&root);
        let repo = root.join("repo");
        let pass = Pass::begin(&opened, &[&repo]).unwrap();
        let (files, skipped) = walked(&pass, "d", &rules(false, "*.o,*/skip,*-ign/", "*.tmp"));
        assert_eq!(
            files,
            [
                "d/B",
                "d/a",
                "d/dangling/f",
                "d/loop/f",
                "d/notdir/f",
                "d/sub/b",
                "d/sub/deep/c"
            ]
        );
        assert_eq!(
            skipped,
            [
                "d/back\\dir: Gossil does not track its path",
                "d/back\\slash: Gossil does not track its path",
                "d/bad-\u{fffd}: its name is not UTF-8",
                "d/dangling/_FOSSIL_: it is a symlink",
                "d/linkdir: it is a symlink",
                "d/linkfile: it is a symlink",
                "d/loop/_FOSSIL_: it is a symlink",
                "d/notdir/_FOSSIL_: it is a symlink",
            ]
        );
        // With dot files, `.hid` and `.dot` come in; `.gossil` at any depth and in any
        // case, `.git` by its pattern and the legacy `.fos` at the root stay out.
        let (files, _) = walked(&pass, "", &rules(true, ".git/*,*.o,*.tmp,d/skip/", ""));
        assert_eq!(
            files,
            [
                "d/.dot",
                "d/.hid/x",
                "d/B",
                "d/a",
                "d/dangling/f",
                "d/gfile/.gossil",
                "d/loop/f",
                "d/notdir/f",
                "d/sub/b",
                "d/sub/deep/c",
                "outside/o",
                "top",
            ]
        );
        // A start directory that a pattern matches with a final `/` gives nothing.
        assert_eq!(
            walked(&pass, "d", &rules(false, "d/", "")).0,
            Vec::<String>::new()
        );
        // A start directory is walked even when it is a nested checkout, as in Fossil,
        // and its `.gossil` directory stays out, even with dot files.
        for dotfiles in [false, true] {
            assert_eq!(
                walked(&pass, "d/nested", &rules(dotfiles, "", "")).0,
                ["d/nested/n"]
            );
        }
        pass.finish().unwrap();
    }

    /// A claim of a compartment leaves out a file it matches, and a folder whose path it
    /// matches with or without a final `/`, after the ignore patterns.
    /// The walk does not enter such a folder. A pass finds `.git` at the root, as a
    /// folder or a file, and nowhere else.
    /// # Panics
    /// Panics if a walk or a lookup differs.
    #[test]
    fn a_walk_leaves_out_the_claimed_paths_and_a_pass_finds_git() {
        let temp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(temp.path()).unwrap();
        for file in [
            ".claude/a.json",
            ".claude/deep/b",
            "scratch/s",
            "trace/t",
            "notes.txt",
            "src/notes.txt",
            "src/main.c",
            "ign/x",
            "sub/.git/config",
        ] {
            std::fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
            std::fs::write(root.join(file), b"x").unwrap();
        }
        let opened = opened(&root);
        let pass = Pass::begin(&opened, &[]).unwrap();
        assert!(!pass.git_worktree().unwrap());
        let claims = crate::compartment_paths::Claims::new(&[(
            "agent".to_owned(),
            vec![
                ".claude/*".to_owned(),
                "scratch".to_owned(),
                "notes.txt".to_owned(),
                "ign/*".to_owned(),
            ],
        )])
        .unwrap();
        let mut guarded = rules(true, "ign/*", "");
        guarded.claims = Some(&claims);
        let (files, skipped) = walked(&pass, "", &guarded);
        assert_eq!(
            files,
            ["src/main.c", "src/notes.txt", "sub/.git/config", "trace/t"]
        );
        assert_eq!(
            skipped,
            [
                ".claude: claimed true by Some(\"agent\") with .claude/*",
                "notes.txt: claimed false by Some(\"agent\") with notes.txt",
                "scratch: claimed true by Some(\"agent\") with scratch"
            ]
        );
        pass.finish().unwrap();
        for git in ["dir", "file"] {
            let path = root.join(".git");
            if git == "dir" {
                std::fs::create_dir(&path).unwrap();
            } else {
                std::fs::write(&path, b"gitdir: elsewhere").unwrap();
            }
            let pass = Pass::begin(&opened, &[]).unwrap();
            assert!(pass.git_worktree().unwrap(), "{git}");
            pass.finish().unwrap();
            if git == "dir" {
                std::fs::remove_dir(&path).unwrap();
            }
        }
    }

    /// A captured path is a name of a version, and the folder that holds them is not, so
    /// no manifest may hold a file at `.gossil/capture`.
    /// # Panics
    /// Panics if a name is judged wrongly.
    #[test]
    fn checked_name_takes_a_captured_path_and_not_its_folder() {
        for good in ["a/b", ".gossil/capture/t/a", ".gossil/capture/t/d/e"] {
            assert!(checked_name(good, limits()).is_ok(), "{good}");
        }
        for bad in [
            ".gossil/capture",
            ".gossil/capture/",
            ".gossil/x",
            ".gossil/capture/..",
        ] {
            assert!(checked_name(bad, limits()).is_err(), "{bad}");
        }
        let long = format!(".gossil/capture/t/{}", "x".repeat(limits().path_bytes));
        assert!(checked_name(&long, limits()).is_err());
    }

    /// Fossil's checkout database names, with their suffixes, are reserved in any
    /// case. `.fos` is reserved only at the root.
    /// # Panics
    /// Panics if a name is classed wrongly.
    #[test]
    fn fossil_reserved_names_follow_file_is_reserved_name() {
        for name in [
            "_FOSSIL_",
            "_fossil_",
            ".fslckout",
            ".FSLCKOUT-wal",
            "_FOSSIL_-shm",
            "_FOSSIL_-journal",
            "x_FOSSIL_-wal",
            "x.fslckout-journal",
        ] {
            assert!(fossil_reserved(name.as_bytes(), false), "{name}");
        }
        for name in [
            "x_FOSSIL_",
            "_FOSSIL_x",
            ".fos",
            ".fos-wal",
            "fossil",
            "_FOSSIL_-log",
        ] {
            assert!(!fossil_reserved(name.as_bytes(), false), "{name}");
        }
        assert!(fossil_reserved(b".fos", true));
        assert!(fossil_reserved(b".fos-shm", true));
    }

    /// The names of the copies that `gos v backup` makes, and of their SQLite files, are
    /// copies. Names that only look alike are not.
    /// # Panics
    /// Panics if a name is judged wrongly.
    #[test]
    fn backup_copy_names_are_found() {
        for name in [
            "work.gossil.before-restore-20261207T101500Z",
            "work.gossil.before-restore-20261207T101500Z-2",
            "work.gossil.before-restore-20261207T101500Z-wal",
            "r.before-restore-20261207T101500Z-12-shm",
            ".restore-123-456",
            ".restore-123-456-journal",
            ".work.gossil.backup-77-1765184400000000000",
            ".b.backup-1-2-wal",
        ] {
            assert!(backup_copy(name.as_bytes()), "{name}");
        }
        for name in [
            "before-restore-20261207T101500Z",
            "work.before-restore-2026120T101500Z",
            "work.before-restore-20261207T101500Z-",
            "work.before-restore-20261207T101500Z-x",
            "work.before-restore-20261207X101500Z",
            ".restore-123",
            ".restore-123-",
            ".restore-a-1",
            "restore-1-2",
            "x.backup-1-2",
            "..backup-1-2",
            ".x.backup-1",
            "notes.md",
        ] {
            assert!(!backup_copy(name.as_bytes()), "{name}");
        }
    }

    /// The listing helpers refuse a descriptor that is not a directory, give `None`
    /// for an absent entry, and tell the end of a directory from a failed read.
    /// # Panics
    /// Panics if a helper accepts a failure or refuses a success.
    #[test]
    fn the_listing_helpers_refuse_failures() {
        let temp = tempfile::tempdir().unwrap();
        let file_path = temp.path().join("f");
        std::fs::write(&file_path, b"f").unwrap();
        let file = std::fs::File::open(&file_path).unwrap();
        let directory = std::fs::File::open(temp.path()).unwrap();
        assert!(unix::entries(&file, |_| Ok(())).is_err());
        let absent = unix::name(b"absent").unwrap();
        assert!(
            unix::entry_stat_if_present(&directory, &absent)
                .unwrap()
                .is_none()
        );
        assert!(unix::entry_stat_if_present(&file, &absent).is_err());
        assert!(unix::read_end(std::io::Error::from_raw_os_error(0)).is_ok());
        assert!(unix::read_end(std::io::Error::from_raw_os_error(libc::EIO)).is_err());
    }

    /// The listing charges each name while it reads the directory, and stops at the
    /// first charge that refuses. A walk with work for three entries refuses a
    /// directory of ten during the read, before it reports any file.
    /// # Panics
    /// Panics if the listing reads on after a refused charge, or the walk passes.
    #[test]
    fn a_listing_stops_at_the_first_refused_charge() {
        let temp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(temp.path()).unwrap();
        for index in 0..10 {
            std::fs::write(root.join(format!("f{index}")), b"x").unwrap();
        }
        let directory = std::fs::File::open(&root).unwrap();
        let mut charged = 0;
        let error = unix::entries(&directory, |_| {
            charged += 1;
            if charged == 3 {
                Err(StorageError::state("stop"))
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        assert_eq!((error.operation.as_str(), charged), ("stop", 3));
        let opened = opened(&root);
        let pass = Pass::begin(&opened, &[]).unwrap();
        // Each entry of the root charges its name, of 2 bytes, and 256 bytes.
        let mut work = crate::storage::content::Budget::new(crate::storage::Limits {
            max_stored_bytes: 128,
            max_output_bytes: 128,
            max_total_stored_bytes: 128,
            max_total_decoded_bytes: 3 * 258,
        })
        .unwrap();
        let mut found = Vec::new();
        let error = pass
            .walk("", &rules(false, "", ""), limits(), &mut work, &mut found)
            .unwrap_err();
        assert_eq!(error.operation, "total decoded content limit");
        assert!(found.is_empty());
    }

    /// A walk refuses a directory that it cannot open or read, and names the path in
    /// the refusal. A Fossil database symlink whose target it cannot look up is no
    /// refusal, as in Fossil. Root opens and reads every directory, so the walks run
    /// only for another user.
    /// # Panics
    /// Panics if the walk passes, or the refusal names another path.
    #[test]
    fn a_walk_names_the_directory_that_it_cannot_read() {
        let failed = |path: &str| format!("checkout filesystem syscall failed at {path:?}");
        // Another refusal keeps its text.
        let other = StorageError::state("other");
        assert_eq!(at_path(other, "d").operation, "other");
        assert_eq!(
            at_path(StorageError::state(SYSCALL_FAILED), "").operation,
            failed(".")
        );
        for _ in 0..runs_unless_root() {
            unreadable_walks();
        }
    }

    /// Run the walks of [`a_walk_names_the_directory_that_it_cannot_read`] over
    /// directories that they cannot open or read.
    /// # Panics
    /// Panics if a walk passes, or names another path.
    fn unreadable_walks() {
        use std::os::unix::fs::PermissionsExt;
        let failed = |path: &str| format!("checkout filesystem syscall failed at {path:?}");
        let temp = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(temp.path()).unwrap();
        let root = base.join("root");
        for file in ["shut/none/f", "rd/ronly/f", "ln/x/f", "locked/db"] {
            std::fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
            std::fs::write(root.join(file), b"f").unwrap();
        }
        symlink("../../locked/db", root.join("ln/x/_FOSSIL_")).unwrap();
        let mode = |path: &str, mode| {
            std::fs::set_permissions(root.join(path), std::fs::Permissions::from_mode(mode))
                .unwrap();
        };
        // Search only, so the open fails; read only, so each lookup fails.
        mode("shut/none", 0o000);
        mode("rd/ronly", 0o400);
        mode("locked", 0o000);
        let opened = opened(&root);
        let pass = Pass::begin(&opened, &[]).unwrap();
        let mut work = crate::storage::content::Budget::new(crate::storage::Limits {
            max_stored_bytes: 128,
            max_output_bytes: 128,
            max_total_stored_bytes: 128,
            max_total_decoded_bytes: 16 << 20,
        })
        .unwrap();
        let mut refusal = |start: &str| {
            pass.walk(
                start,
                &rules(false, "", ""),
                limits(),
                &mut work,
                &mut Vec::new(),
            )
            .unwrap_err()
            .operation
        };
        let cases = [
            ("shut", failed("shut/none")),
            ("shut/none", failed("shut/none")),
            ("rd", failed("rd/ronly")),
            ("rd/ronly", failed("rd/ronly")),
        ];
        let seen: Vec<_> = cases.iter().map(|(start, _)| refusal(start)).collect();
        // A Fossil database symlink whose target cannot be looked up does not mark a
        // checkout, as in Fossil, so the walk goes on.
        let mut found = Vec::new();
        let passed = pass.walk("ln", &rules(false, "", ""), limits(), &mut work, &mut found);
        mode("shut/none", 0o700);
        mode("rd/ronly", 0o700);
        mode("locked", 0o700);
        for ((start, wanted), got) in cases.iter().zip(seen) {
            assert_eq!(&got, wanted, "{start}");
        }
        passed.unwrap();
        assert!(
            found
                .iter()
                .any(|entry| matches!(entry, Found::File(path) if path == "ln/x/f"))
        );
    }

    /// A pattern list whose candidate ceiling is too small refuses the walk.
    /// # Panics
    /// Panics if the walk accepts the path over the ceiling.
    #[test]
    fn a_pattern_failure_refuses_the_walk() {
        let temp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(temp.path()).unwrap();
        std::fs::create_dir(root.join("long-directory")).unwrap();
        std::fs::write(root.join("long-directory/file"), b"x").unwrap();
        let opened = opened(&root);
        let pass = Pass::begin(&opened, &[]).unwrap();
        let limits = crate::glob::Limits {
            list_bytes: 64,
            candidate_bytes: 4,
            patterns: 4,
            expression_bytes: 64,
        };
        let narrow = WalkRules {
            dotfiles: false,
            ignore: crate::glob::glob_create(Some(b"*.o"), limits).unwrap(),
            clean: crate::glob::glob_create(None, limits).unwrap(),
            claims: None,
        };
        let mut work = crate::storage::content::Budget::new(crate::storage::Limits {
            max_stored_bytes: 128,
            max_output_bytes: 128,
            max_total_stored_bytes: 128,
            max_total_decoded_bytes: 16 << 20,
        })
        .unwrap();
        assert_eq!(
            pass.walk(
                "",
                &narrow,
                super::tests::limits(),
                &mut work,
                &mut Vec::new()
            )
            .unwrap_err()
            .operation,
            "add ignore pattern"
        );
        // Exhausted work refuses the walk too.
        let mut tiny = crate::storage::content::Budget::new(crate::storage::Limits {
            max_stored_bytes: 1,
            max_output_bytes: 1,
            max_total_stored_bytes: 1,
            max_total_decoded_bytes: 1,
        })
        .unwrap();
        assert!(
            pass.walk(
                "",
                &rules(false, "", ""),
                super::tests::limits(),
                &mut tiny,
                &mut Vec::new()
            )
            .is_err()
        );
        // A start path that is not a directory refuses the walk.
        assert!(
            pass.walk(
                "long-directory/file",
                &rules(false, "", ""),
                super::tests::limits(),
                &mut work,
                &mut Vec::new()
            )
            .is_err()
        );
        assert!(pass.is_directory("long-directory").unwrap());
        assert!(!pass.is_directory("long-directory/file").unwrap());
        assert!(!pass.is_directory("absent").unwrap());
        assert!(pass.is_directory("absent/child").is_err());
        // A path over the path ceiling is reported, and no pattern is matched against it,
        // even one that would leave it out.
        let short = TrackingLimits {
            path_bytes: 8,
            ..super::tests::limits()
        };
        let mut found = Vec::new();
        pass.walk(
            "",
            &rules(false, "long-*", ""),
            short,
            &mut work,
            &mut found,
        )
        .unwrap();
        assert!(matches!(
            found.as_slice(),
            [Found::Skipped(path, "Gossil does not track its path", _)] if path == "long-directory"
        ));
    }

    /// A walk refuses a directory that is replaced between its listing and its open,
    /// by a symlink or by a file, and names it in the refusal.
    /// # Panics
    /// Panics if the walk passes, or names another path.
    #[test]
    fn a_walk_refuses_a_directory_replaced_during_the_walk() {
        for replacement in ["symlink", "file"] {
            let temp = tempfile::tempdir().unwrap();
            let root = std::fs::canonicalize(temp.path()).unwrap();
            std::fs::create_dir_all(root.join("d/sub")).unwrap();
            std::fs::write(root.join("d/sub/f"), b"x").unwrap();
            std::fs::create_dir(root.join("elsewhere")).unwrap();
            let opened = opened(&root);
            let pass = Pass::begin(&opened, &[]).unwrap();
            let sub = root.join("d/sub");
            let (moved, elsewhere) = (root.join("moved"), root.join("elsewhere"));
            WALK_LISTED.with(|slot| {
                slot.set(Some(Box::new(move || {
                    std::fs::rename(&sub, &moved).unwrap();
                    if replacement == "symlink" {
                        symlink(&elsewhere, &sub).unwrap();
                    } else {
                        std::fs::write(&sub, b"file").unwrap();
                    }
                })))
            });
            let mut work = crate::storage::content::Budget::new(crate::storage::Limits {
                max_stored_bytes: 128,
                max_output_bytes: 128,
                max_total_stored_bytes: 128,
                max_total_decoded_bytes: 16 << 20,
            })
            .unwrap();
            let error = pass
                .walk(
                    "d",
                    &rules(false, "", ""),
                    limits(),
                    &mut work,
                    &mut Vec::new(),
                )
                .unwrap_err();
            WALK_LISTED.with(|slot| slot.set(None));
            assert_eq!(
                error.operation, "checkout filesystem syscall failed at \"d/sub\"",
                "{replacement}"
            );
        }
    }

    /// A pass refuses a root path that names another directory between two of its
    /// captures. The second capture still reads the registered directory through the
    /// held descriptor, and never the other one, and [`Pass::finish`] refuses the pass.
    /// Also, a directory edge replaced after the walk of a capture is refused without a
    /// root recheck.
    /// # Panics
    /// Panics if a capture reads the other directory, or if the pass accepts the swap.
    #[test]
    fn a_root_swapped_between_two_captures_of_a_pass_is_refused() {
        /// Select what takes the place of the registered root path.
        enum Change {
            /// The root moves away, and another directory takes its name.
            Renamed,
            /// The root moves away, and a symlink to another directory takes its name.
            Symlink,
            /// An ancestor of the root moves away, and another tree takes its name.
            Ancestor,
        }
        for change in [Change::Renamed, Change::Symlink, Change::Ancestor] {
            let temp = tempfile::tempdir().unwrap();
            let base = std::fs::canonicalize(temp.path()).unwrap();
            let ancestor = base.join("ancestor");
            let root = ancestor.join("root");
            let outside = base.join("outside");
            std::fs::create_dir_all(root.join("dir")).unwrap();
            std::fs::create_dir_all(outside.join("root/dir")).unwrap();
            std::fs::write(root.join("one"), b"first").unwrap();
            std::fs::write(root.join("dir/two"), b"registered").unwrap();
            std::fs::write(outside.join("root/dir/two"), b"outside").unwrap();
            std::fs::write(outside.join("root/one"), b"outside").unwrap();
            let opened = opened(&root);
            let mut work = crate::storage::content::Budget::new(crate::storage::Limits {
                max_stored_bytes: 128,
                max_output_bytes: 128,
                max_total_stored_bytes: 128,
                max_total_decoded_bytes: 16 << 20,
            })
            .unwrap();
            let pass = Pass::begin(&opened, &[]).unwrap();
            let first = pass.capture("one", &[], limits(), 1024, &mut work).unwrap();
            assert_eq!(first.bytes, b"first");
            match change {
                Change::Renamed => {
                    std::fs::rename(&root, base.join("moved")).unwrap();
                    std::fs::rename(outside.join("root"), &root).unwrap();
                }
                Change::Symlink => {
                    std::fs::rename(&root, base.join("moved")).unwrap();
                    symlink(outside.join("root"), &root).unwrap();
                }
                Change::Ancestor => {
                    std::fs::rename(&ancestor, base.join("moved")).unwrap();
                    std::fs::rename(&outside, &ancestor).unwrap();
                }
            }
            let second = pass
                .capture("dir/two", &[], limits(), 1024, &mut work)
                .unwrap();
            assert_eq!(second.bytes, b"registered");
            // The walk from `/` refuses a symlink before it compares identities.
            let refusal = match change {
                Change::Symlink => "checkout filesystem syscall failed",
                Change::Renamed | Change::Ancestor => "registered root or ancestor replaced",
            };
            assert_eq!(pass.finish().unwrap_err().operation, refusal);
            assert!(Pass::begin(&opened, &[]).is_err());
            assert_eq!(std::fs::read(root.join("dir/two")).unwrap(), b"outside");
        }
        // A directory edge that changes after the walk is refused by the edges alone.
        let temp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(temp.path()).unwrap();
        std::fs::create_dir(root.join("dir")).unwrap();
        std::fs::write(root.join("dir/file"), b"original").unwrap();
        let opened = opened(&root);
        let parent = opened.parent_within("dir/file").unwrap();
        parent.recheck_edges().unwrap();
        std::fs::rename(root.join("dir"), root.join("saved")).unwrap();
        std::fs::create_dir(root.join("dir")).unwrap();
        assert_eq!(
            parent.recheck_edges().unwrap_err().operation,
            "checkout parent replaced"
        );
        std::fs::remove_dir(root.join("dir")).unwrap();
        symlink(root.join("saved"), root.join("dir")).unwrap();
        assert!(parent.recheck_edges().is_err());
    }

    /// Refuse zero bounds, unqualified spelling, unreadable protected paths and replaced leaves.
    /// # Panics
    /// Panics if fixture setup fails or a bound, protected-path or replacement check fails.
    #[test]
    fn finite_path_limits_and_protected_observation_fail_closed() {
        for bound in [
            TrackingLimits {
                paths: 0,
                ..limits()
            },
            TrackingLimits {
                path_bytes: 0,
                ..limits()
            },
            TrackingLimits {
                components: 0,
                ..limits()
            },
            TrackingLimits {
                io_buffer_bytes: 0,
                ..limits()
            },
        ] {
            assert_eq!(
                checked_path("file", bound).unwrap_err().operation,
                "tracking limits must be nonzero"
            );
        }
        #[cfg(target_os = "macos")]
        assert_eq!(
            checked_path("é", limits()).unwrap_err().operation,
            "non-ASCII platform collision semantics are not qualified"
        );
        let temp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(temp.path()).unwrap();
        let path = root.join("file");
        std::fs::write(&path, b"original").unwrap();
        let file = File::open(&path).unwrap();
        let before = Facts::read(&file).unwrap();
        let protected = path.join("impossible-child");
        assert_eq!(
            reject_protected((before.device, before.inode), &[&protected])
                .unwrap_err()
                .operation,
            "tracking protected metadata"
        );
        std::fs::rename(&path, root.join("saved")).unwrap();
        std::fs::write(&path, b"replacement").unwrap();
        let replacement = File::open(&path).unwrap();
        assert_eq!(
            require_same_leaf(&before, &replacement)
                .unwrap_err()
                .operation,
            "tracking leaf replaced"
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"replacement");
        assert_eq!(std::fs::read(root.join("saved")).unwrap(), b"original");
    }

    /// [`lock_probe`] tries the lock of the file that this environment variable names.
    const PROBE: &str = "GOSSIL_TRACKING_LOCK_PROBE";

    /// Take or try a POSIX write lock on the whole of an open file, as SQLite does.
    /// # Arguments
    /// * `file` - The open file.
    /// # Returns
    /// The result of `fcntl` with `F_SETLK`.
    fn write_lock(file: &File) -> std::io::Result<()> {
        use std::os::fd::AsRawFd;
        // SAFETY: an all-zero flock is a valid record, and the fields are set below.
        let mut lock: libc::flock = unsafe { std::mem::zeroed() };
        lock.l_type = libc::F_WRLCK as _;
        lock.l_whence = libc::SEEK_SET as _;
        // SAFETY: the descriptor is open and the record lives through the call.
        if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETLK, &lock) } == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    /// This test runs as a child process that [`lock_held`] starts for the lock tests.
    /// It tries to lock the file that [`PROBE`] names, and fails when it gets the lock,
    /// because the parent must still hold it. With no [`PROBE`] it does nothing.
    /// # Panics
    /// Panics when the lock is free.
    #[test]
    #[ignore = "a child process that lock_held starts for the lock tests"]
    fn lock_probe() {
        std::env::var_os(PROBE)
            .iter()
            .for_each(|path| probe_lock(Path::new(path)));
    }

    /// Fail when the lock of a file is free, as [`lock_probe`] asks.
    /// # Arguments
    /// * `path` - The file that the parent locked.
    /// # Panics
    /// Panics when the lock is free.
    fn probe_lock(path: &Path) {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .unwrap();
        let error = write_lock(&file).expect_err("the lock of the parent was dropped");
        assert!(
            matches!(error.raw_os_error(), Some(libc::EAGAIN | libc::EACCES)),
            "{error}"
        );
    }

    /// Say whether this process still holds its lock on a file, by a child process
    /// that tries to take it.
    /// # Arguments
    /// * `path` - The locked file.
    /// # Returns
    /// Whether the child found the lock held.
    fn lock_held(path: &Path) -> bool {
        let name = format!("{}::lock_probe", module_path!());
        let name = name
            .split_once("::")
            .map_or(name.as_str(), |(_, rest)| rest);
        std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--ignored", "--quiet", "--test-threads=1"])
            .env(PROBE, path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap()
            .success()
    }

    /// An open refuses a leaf that another file replaced between the read of its
    /// identity and the open. It keeps the open descriptor, so a close cannot drop
    /// the locks of SQLite.
    ///
    /// The test puts a hard link to the locked database at the name of the leaf
    /// inside `admit`, which runs between the two calls.
    /// # Panics
    /// Panics if the open accepts the replaced leaf or drops the lock.
    #[test]
    fn a_leaf_replaced_before_the_open_is_refused_and_keeps_the_locks() {
        let temp = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(temp.path()).unwrap();
        let root = base.join("root");
        std::fs::create_dir_all(&root).unwrap();
        let database = base.join("repo");
        std::fs::write(&database, b"database bytes").unwrap();
        std::fs::write(root.join("leaf"), b"ordinary").unwrap();
        std::fs::hard_link(&database, root.join("spare")).unwrap();
        let held = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&database)
            .unwrap();
        write_lock(&held).unwrap();
        let opened = opened(&root);
        let parent = opened.parent_within("leaf").unwrap();
        let name = unix::name(b"leaf").unwrap();
        let error = parent
            .regular(&name, |_| {
                std::fs::rename(root.join("spare"), root.join("leaf")).unwrap();
                Ok(())
            })
            .err()
            .unwrap();
        assert_eq!(error.operation, "tracking leaf replaced");
        assert!(lock_held(&database), "the refused open dropped the lock");
        drop(held);
    }

    /// When the facts of a leaf change after a capture reads it, the capture refuses
    /// the leaf before it opens it again. So a hard link to the database put at the
    /// name of the leaf is never opened, and SQLite keeps its locks.
    /// # Panics
    /// Panics if the capture accepts the replaced leaf or drops the lock.
    #[test]
    fn a_leaf_replaced_after_the_read_is_not_opened_again() {
        let temp = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(temp.path()).unwrap();
        let root = base.join("root");
        std::fs::create_dir_all(&root).unwrap();
        let database = base.join("repo");
        std::fs::write(&database, b"database bytes").unwrap();
        std::fs::write(root.join("leaf"), b"ordinary").unwrap();
        std::fs::hard_link(&database, root.join("spare")).unwrap();
        let held = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&database)
            .unwrap();
        write_lock(&held).unwrap();
        let opened = opened(&root);
        let (from, to) = (root.join("spare"), root.join("leaf"));
        CAPTURE_READ.with(|slot| {
            slot.set(Some(Box::new(move || std::fs::rename(&from, &to).unwrap())));
        });
        let error = capture(&opened, "leaf", &[], limits(), 1024).err().unwrap();
        CAPTURE_READ.with(|slot| slot.set(None));
        assert_eq!(error.operation, "tracking leaf replaced");
        assert!(lock_held(&database), "the second open dropped the lock");
        drop(held);
    }

    /// A pass refuses a hard link to the database before it opens it, so SQLite keeps
    /// its POSIX locks on the database.
    ///
    /// When a process closes any descriptor of a file, the system drops every POSIX
    /// lock of the process on that file. The test holds a write lock on the database.
    /// A child process checks that the lock is still held after the pass refuses
    /// each alias through `observe`, `capture` and `recheck`. Without the refusal before
    /// the open, the first refusal drops the lock.
    /// # Panics
    /// Panics if a pass accepts an alias or drops the lock.
    #[test]
    fn a_refused_link_to_the_database_keeps_its_locks() {
        let temp = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(temp.path()).unwrap();
        let directory = base.join("dbdir");
        let root = base.join("root");
        std::fs::create_dir_all(root.join(".gossil")).unwrap();
        std::fs::create_dir_all(&directory).unwrap();
        let database = directory.join("repo");
        std::fs::write(&database, b"database bytes").unwrap();
        std::fs::hard_link(&database, root.join("db-alias")).unwrap();
        let held = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&database)
            .unwrap();
        write_lock(&held).unwrap();
        assert!(lock_held(&database), "the probe does not see the lock");
        let identity = std::fs::metadata(&database).unwrap();
        let folder = std::fs::metadata(&directory).unwrap();
        let opened = opened(&root);
        let guard = Guard::new(
            &database,
            (identity.dev(), identity.ino()),
            (folder.dev(), folder.ino()),
            &opened,
        )
        .unwrap();
        let mut work = crate::storage::content::Budget::new(crate::storage::Limits {
            max_stored_bytes: 128,
            max_output_bytes: 128,
            max_total_stored_bytes: 128,
            max_total_decoded_bytes: 16 << 20,
        })
        .unwrap();
        let reserved = "selected repository path is reserved";
        let named: [&Path; 1] = [&database];
        let none: [&Path; 0] = [];
        let guarded = Pass::guarded(&opened, &none, &guard).unwrap();
        let plain = Pass::begin(&opened, &named).unwrap();
        for pass in [&guarded, &plain] {
            let error = pass.observe("db-alias", limits(), &mut work).err().unwrap();
            assert_eq!(error.operation, reserved);
            assert!(lock_held(&database), "observe dropped the lock");
            let error = pass
                .capture("db-alias", &none, limits(), 1024, &mut work)
                .err()
                .unwrap();
            assert_eq!(error.operation, reserved);
            assert!(lock_held(&database), "capture dropped the lock");
            let seen = Observed {
                edges: Vec::new(),
                facts: Facts::read(&held).unwrap(),
            };
            let error = pass.recheck("db-alias", &seen).err().unwrap();
            assert_eq!(error.operation, reserved);
            assert!(lock_held(&database), "recheck dropped the lock");
        }
        // A capture with no pass refuses the named database before the open too.
        let error = capture(&opened, "db-alias", &named, limits(), 1024)
            .err()
            .unwrap();
        assert_eq!(error.operation, reserved);
        assert!(
            lock_held(&database),
            "a capture with no pass dropped the lock"
        );
        drop(held);
        assert!(!lock_held(&database), "the probe sees a lock that is gone");
    }
}
