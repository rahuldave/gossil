//! Write, replace and remove checkout files through the held root descriptor.
//!
//! An update writes the files of a version with these calls. Each call opens every
//! directory of its path from the held root, with no symlink followed. It refuses
//! the database and its sidecars, by identity and by name, and the `.gossil`
//! directory.
//!
//! A call writes a file first to a temporary file in the same directory. The
//! call syncs the temporary file and then renames it into place. A rename that
//! creates a file refuses a name that exists, so it never replaces an untracked
//! file that appeared during the command. Before a rename replaces a file, the
//! call checks that the file still has the facts that the caller checked. A few microseconds pass
//! between that check and the rename, and no system call closes that gap.
//!
//! ## Recommendations
//! Check the state of each leaf immediately before the call that changes it.
use super::unix::{self, Facts, Kind, Parent};
use super::{Pass, StorageError};
use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::Write;
use std::os::fd::{AsRawFd, FromRawFd};

/// The kind of an entry, with no symlink followed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::storage::repository) enum LeafKind {
    /// A regular file.
    File,
    /// A directory.
    Directory,
    /// A symbolic link.
    Symlink,
    /// A FIFO, a socket, a device or another object.
    Other,
}

impl LeafKind {
    /// Name the kind for a person.
    /// # Returns
    /// A short noun phrase.
    pub(in crate::storage::repository) fn noun(self) -> &'static str {
        match self {
            Self::File => "a file",
            Self::Directory => "a directory",
            Self::Symlink => "a symlink",
            Self::Other => "a special file",
        }
    }
}

/// Convert the kind of the reader of directories.
/// # Arguments
/// * `kind` - The kind that `lstat` gave.
/// # Returns
/// The same kind.
fn leaf_kind(kind: Kind) -> LeafKind {
    match kind {
        Kind::File => LeafKind::File,
        Kind::Directory => LeafKind::Directory,
        Kind::Symlink => LeafKind::Symlink,
        Kind::Other => LeafKind::Other,
    }
}

/// The facts of one leaf that a command saw, which are its identity, mode, size and times.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::storage::repository) struct Seen(Facts);

impl Seen {
    /// Give the modification time in whole seconds.
    /// # Returns
    /// The time.
    pub(in crate::storage::repository) fn mtime(&self) -> i64 {
        self.0.mtime
    }
    /// Give the inode and the change time.
    /// # Returns
    /// The identity, or `None` when the change time does not fit.
    pub(in crate::storage::repository) fn identity(
        &self,
    ) -> Option<crate::storage::repository::signature::Identity> {
        self.0.identity()
    }
    /// Say whether any executable bit is set, as Fossil's `file_isexe` reads it.
    /// # Returns
    /// The native executable flag, 0 or 1.
    pub(in crate::storage::repository) fn executable(&self) -> i64 {
        i64::from(self.0.mode & 0o111 != 0)
    }
}

/// What a path names in the checkout, with no symlink followed.
pub(in crate::storage::repository) enum OnDisk {
    /// Nothing is at the path, or a directory of the path is absent.
    Absent,
    /// A directory of the path is something else.
    Blocked {
        /// The path of that entry.
        at: String,
        /// Its kind. A directory whose spelling differs counts as another object.
        kind: LeafKind,
    },
    /// An entry is at the path.
    Leaf {
        /// Its kind.
        kind: LeafKind,
        /// Its facts.
        seen: Seen,
    },
}

/// The result of an install.
pub(in crate::storage::repository) enum Installed {
    /// The file is in place, with these facts.
    Done(Seen),
    /// The path did not hold what the caller checked, and nothing changed at it.
    Conflict(String),
}

/// A directory of the checkout opened for writes, with the edges that reached it.
pub(in crate::storage::repository) struct WriteParent(Parent);

/// The step of a test, called with the point and the path.
#[cfg(test)]
pub(in crate::storage::repository) type Step =
    Box<dyn FnMut(&str, &str) -> Result<(), StorageError>>;

#[cfg(test)]
thread_local! {
    /// A test sets a step here. An update calls it at each named point of its writes,
    /// with the point and the path, and stops with the error that it gives.
    pub(in crate::storage::repository) static HOOK: std::cell::RefCell<Option<Step>> = const { std::cell::RefCell::new(None) };
    /// A test sets this to make a rename of a new file take the fallback of a hard
    /// link and an unlink.
    pub(in crate::storage::repository) static NO_NATIVE_RENAME: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run the step of a test at a named point of an update.
/// # Arguments
/// * `point` - The name of the point.
/// * `path` - The path at the point, or `""`.
/// # Returns
/// Success, unless a test step refuses.
/// # Errors
/// Gives the refusal of the test step.
pub(in crate::storage::repository) fn hook(point: &str, path: &str) -> Result<(), StorageError> {
    #[cfg(test)]
    {
        let step = HOOK.with(|slot| slot.borrow_mut().take());
        if let Some(mut step) = step {
            let result = step(point, path);
            HOOK.with(|slot| {
                slot.borrow_mut().get_or_insert(step);
            });
            return result;
        }
        Ok(())
    }
    #[cfg(not(test))]
    {
        let _ = (point, path);
        Ok(())
    }
}

/// Split a path into its directories and its leaf.
/// # Arguments
/// * `path` - A checked relative path.
/// # Returns
/// The directories, in order, and the leaf.
fn split(path: &str) -> (Vec<&str>, &str) {
    match path.rsplit_once('/') {
        Some((directories, leaf)) => (directories.split('/').collect(), leaf),
        None => (Vec::new(), path),
    }
}

/// Give the leaf name of a path as a system call argument.
/// # Arguments
/// * `path` - A checked relative path.
/// # Returns
/// The last component.
/// # Errors
/// Refuses a name with NUL.
fn leaf_name(path: &str) -> Result<CString, StorageError> {
    unix::name(split(path).1.as_bytes())
}

/// Set or clear the executable bits of a mode, as Fossil's `file_setexe` does.
///
/// For an executable file, when the owner has no `x` bit, it adds an `x` bit where
/// the matching `r` bit is set. For a file that is not executable, when the owner
/// has an `x` bit, it clears all `x` bits. Otherwise it keeps the mode.
/// # Arguments
/// * `mode` - The permission bits.
/// * `executable` - Whether the file must be executable.
/// # Returns
/// The new permission bits.
pub(in crate::storage::repository) fn set_executable(mode: u32, executable: bool) -> u32 {
    if executable {
        if mode & 0o100 == 0 {
            mode | ((mode & 0o444) >> 2)
        } else {
            mode
        }
    } else if mode & 0o100 != 0 {
        mode & !0o111
    } else {
        mode
    }
}

/// Say whether a system call failed because nothing is at the name.
/// # Arguments
/// * `error` - The error.
/// # Returns
/// Whether it is `ENOENT`.
fn absent(error: &std::io::Error) -> bool {
    error.raw_os_error() == Some(libc::ENOENT)
}

/// Remove a name from an open directory.
/// # Arguments
/// * `directory` - The directory.
/// * `name` - The name.
/// * `flags` - 0 for a file, or `AT_REMOVEDIR` for an empty directory.
/// # Returns
/// The result of `unlinkat`.
fn unlink_at(directory: &File, name: &CStr, flags: libc::c_int) -> std::io::Result<()> {
    // SAFETY: the descriptor and the name stay live through the call.
    check(unsafe { libc::unlinkat(directory.as_raw_fd(), name.as_ptr(), flags) }).map(drop)
}

/// Turn the return value of a system call into a result.
/// # Arguments
/// * `result` - The return value, negative on failure.
/// # Returns
/// The value, or the error that `errno` holds.
fn check(result: libc::c_int) -> std::io::Result<libc::c_int> {
    if result < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

/// Give the conversion of a failed system call at a path into a storage error.
/// # Arguments
/// * `path` - The path that the error names.
/// # Returns
/// The conversion.
fn failed(path: &str) -> impl FnOnce(std::io::Error) -> StorageError + '_ {
    move |error| super::at_path(unix::io(error), path)
}

/// Give the value of a lookup, or `None` when nothing is at the name.
/// # Arguments
/// * `result` - The result of the lookup.
/// * `path` - The path that an error names.
/// # Returns
/// The value, or `None` for `ENOENT`.
/// # Errors
/// Gives each other failure, with the path.
fn present<T>(result: std::io::Result<T>, path: &str) -> Result<Option<T>, StorageError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if absent(&error) => Ok(None),
        Err(error) => Err(failed(path)(error)),
    }
}

/// Copy everything that a reader gives into a writer, and retry an interrupted read.
/// # Arguments
/// * `file` - The reader.
/// * `sink` - The writer.
/// # Returns
/// The count of bytes.
fn read_all(file: &mut File, sink: &mut impl Write) -> std::io::Result<u64> {
    std::io::copy(
        &mut std::io::BufReader::with_capacity(64 * 1024, file),
        sink,
    )
}

/// A writer that hashes what it is given and counts it.
struct Hashing(crate::content_hash::Sha3_256);

impl Write for Hashing {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A writer that says whether what it is given is a prefix of some content.
struct Prefix<'a> {
    /// The content.
    content: &'a [u8],
    /// The count of bytes given so far.
    offset: usize,
    /// Whether every byte so far matched.
    same: bool,
}

impl Write for Prefix<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let end = self.offset.saturating_add(bytes.len());
        self.same &= self.content.get(self.offset..end) == Some(bytes);
        self.offset = end;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Rename an entry of a directory to a name that must not exist.
///
/// Linux uses `renameat2` with `RENAME_NOREPLACE`, and macOS `renameatx_np` with
/// `RENAME_EXCL`. Where the file system lacks them, a hard link and an unlink do the
/// same, because `linkat` also refuses a name that exists.
/// # Arguments
/// * `directory` - The directory that holds both names.
/// * `from` - The current name.
/// * `to` - The new name.
/// # Returns
/// The result. `EEXIST` means that an entry has the new name.
fn rename_new(directory: &File, from: &CStr, to: &CStr) -> std::io::Result<()> {
    match native_rename_new(directory, from, to) {
        Err(error)
            if matches!(
                error.raw_os_error(),
                Some(libc::EINVAL | libc::ENOSYS | libc::ENOTSUP)
            ) =>
        {
            link_rename(directory, from, to)
        }
        other => other,
    }
}

/// Rename an entry by the rename of the system that refuses a new name that exists.
/// # Arguments
/// * `directory` - The directory that holds both names.
/// * `from` - The current name.
/// * `to` - The new name.
/// # Returns
/// The result. `EINVAL`, `ENOSYS` or `ENOTSUP` means that the file system lacks it.
pub(super) fn native_rename_new(directory: &File, from: &CStr, to: &CStr) -> std::io::Result<()> {
    #[cfg(test)]
    if NO_NATIVE_RENAME.with(std::cell::Cell::get) {
        return Err(std::io::Error::from_raw_os_error(libc::ENOSYS));
    }
    let fd = directory.as_raw_fd();
    // SAFETY: the descriptor and both names stay live through the call.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    let result = check(unsafe {
        libc::renameat2(fd, from.as_ptr(), fd, to.as_ptr(), libc::RENAME_NOREPLACE)
    });
    // SAFETY: the descriptor and both names stay live through the call.
    #[cfg(target_os = "macos")]
    let result =
        check(unsafe { libc::renameatx_np(fd, from.as_ptr(), fd, to.as_ptr(), libc::RENAME_EXCL) });
    #[cfg(not(any(all(target_os = "linux", target_env = "gnu"), target_os = "macos")))]
    let result = {
        let _ = (fd, from, to);
        Err(std::io::Error::from_raw_os_error(libc::ENOSYS))
    };
    result.map(drop)
}

/// Rename an entry by a hard link and an unlink, which refuses a new name that exists.
/// # Arguments
/// * `directory` - The directory that holds both names.
/// * `from` - The current name.
/// * `to` - The new name.
/// # Returns
/// The result. `EEXIST` means that an entry has the new name.
fn link_rename(directory: &File, from: &CStr, to: &CStr) -> std::io::Result<()> {
    let fd = directory.as_raw_fd();
    // SAFETY: the descriptor and both names stay live through the call; linkat
    // follows no symlink without AT_SYMLINK_FOLLOW.
    check(unsafe { libc::linkat(fd, from.as_ptr(), fd, to.as_ptr(), 0) })?;
    unlink_at(directory, from, 0)
}

impl Pass<'_> {
    /// Give the mode of a new folder before the umask.
    ///
    /// The mode is 0700 for a private pass, and 0777 otherwise, as `mkdir` gives it.
    /// # Returns
    /// The mode.
    fn folder_mode(&self) -> libc::mode_t {
        if self.private { 0o700 } else { 0o777 }
    }

    /// Give the mode of a new file before the umask.
    ///
    /// The mode is 0600 for a private pass, and 0666 otherwise.
    /// # Returns
    /// The mode.
    fn file_mode(&self) -> u16 {
        if self.private { 0o600 } else { 0o666 }
    }

    /// Say what a path names, with no symlink followed, without changing anything.
    /// # Arguments
    /// * `path` - A checked relative path.
    /// # Returns
    /// The state of the path.
    /// # Errors
    /// Refuses a lookup that fails for a reason other than an absent entry.
    pub(in crate::storage::repository) fn locate(
        &self,
        path: &str,
    ) -> Result<OnDisk, StorageError> {
        let (directories, leaf) = split(path);
        let mut current = self.root.descriptor().try_clone().map_err(unix::io)?;
        let mut walked = String::new();
        for part in directories {
            if !walked.is_empty() {
                walked.push('/');
            }
            walked.push_str(part);
            let child = unix::name(part.as_bytes())?;
            match unix::open_directory(&current, &child) {
                Ok(next) => {
                    // A directory reached under another spelling, as on a file system
                    // that ignores case, is refused.
                    unix::exact_spelling(&next, &child)?;
                    current = next;
                }
                Err(error) => {
                    let Some(stat) = present(unix::entry_stat(&current, &child), &walked)? else {
                        return Ok(OnDisk::Absent);
                    };
                    // A directory that cannot be opened is an error, not an entry in
                    // the way.
                    let kind = Kind::of(stat.st_mode);
                    if kind == Kind::Directory {
                        return Err(failed(&walked)(error));
                    }
                    return Ok(OnDisk::Blocked {
                        at: walked,
                        kind: leaf_kind(kind),
                    });
                }
            }
        }
        Ok(
            match present(
                unix::entry_stat(&current, &unix::name(leaf.as_bytes())?),
                path,
            )? {
                Some(stat) => OnDisk::Leaf {
                    kind: leaf_kind(Kind::of(stat.st_mode)),
                    seen: Seen(Facts::from_stat(&stat)),
                },
                None => OnDisk::Absent,
            },
        )
    }

    /// Open the directory that holds a path, for writes, and create each absent
    /// directory of the path when `create` is set.
    ///
    /// Each new directory has mode 0777 less the umask, as `mkdir` gives it, or 0700
    /// less the umask in a private pass, and its parent is synced after it.
    /// # Arguments
    /// * `path` - A checked relative path.
    /// * `create` - Whether to create absent directories.
    /// # Returns
    /// The open directory, or the path of the first directory that is something
    /// else, or absent without `create`.
    /// # Errors
    /// Refuses failed system calls.
    pub(in crate::storage::repository) fn parent_for_write(
        &self,
        path: &str,
        create: bool,
    ) -> Result<Result<WriteParent, String>, StorageError> {
        // A write may make or remove a directory, so the pass walks again after it.
        self.forget_directory();
        let (directories, _) = split(path);
        let mut current = self.root.descriptor().try_clone().map_err(unix::io)?;
        let mut edges = Vec::new();
        let mut walked = String::new();
        for part in directories {
            if !walked.is_empty() {
                walked.push('/');
            }
            walked.push_str(part);
            let child = unix::name(part.as_bytes())?;
            let next = match unix::open_directory(&current, &child) {
                Ok(next) => next,
                Err(error) if absent(&error) && create => {
                    // SAFETY: the descriptor and the name stay live through the call.
                    let made = check(unsafe {
                        libc::mkdirat(current.as_raw_fd(), child.as_ptr(), self.folder_mode())
                    });
                    // Another process may make the directory first.
                    if let Err(error) = made
                        && error.raw_os_error() != Some(libc::EEXIST)
                    {
                        return Err(failed(&walked)(error));
                    }
                    current.sync_all().map_err(unix::io)?;
                    hook("mkdir", &walked)?;
                    match unix::open_directory(&current, &child) {
                        Ok(next) => next,
                        Err(_) => return Ok(Err(walked)),
                    }
                }
                Err(error) => {
                    return match unix::entry_stat(&current, &child) {
                        Ok(stat) if Kind::of(stat.st_mode) == Kind::Directory => {
                            Err(failed(&walked)(error))
                        }
                        _ => Ok(Err(walked)),
                    };
                }
            };
            unix::exact_spelling(&next, &child)?;
            let facts = Facts::read(&next)?;
            edges.push((current, child, facts));
            current = next;
        }
        Ok(Ok(WriteParent(Parent::from_edges(current, edges))))
    }

    /// Give the state of the leaf of a path in its open directory.
    /// # Arguments
    /// * `parent` - The directory of the path.
    /// * `path` - The path.
    /// # Returns
    /// The leaf, or [`OnDisk::Absent`].
    /// # Errors
    /// Refuses a failed lookup.
    pub(in crate::storage::repository) fn leaf(
        &self,
        parent: &WriteParent,
        path: &str,
    ) -> Result<OnDisk, StorageError> {
        Ok(
            match present(
                unix::entry_stat(&parent.0.directory, &leaf_name(path)?),
                path,
            )? {
                Some(stat) => OnDisk::Leaf {
                    kind: leaf_kind(Kind::of(stat.st_mode)),
                    seen: Seen(Facts::from_stat(&stat)),
                },
                None => OnDisk::Absent,
            },
        )
    }

    /// Say whether a path of the checkout names the database, a sidecar of it or a
    /// file in `.gossil`, as the writer would find it before it writes there.
    ///
    /// A path whose directory does not exist yet is not protected, because the
    /// update would make that directory, and it cannot hold the database.
    /// # Arguments
    /// * `path` - The path of a file that the update would write.
    /// # Returns
    /// Whether the writer would refuse the name.
    /// # Errors
    /// Refuses failed system calls.
    pub(in crate::storage::repository) fn protects_path(
        &self,
        path: &str,
    ) -> Result<bool, StorageError> {
        let Ok(parent) = self.parent_for_write(path, false)? else {
            return Ok(false);
        };
        Ok(self
            .refuse_protected_name(&parent, &leaf_name(path)?)
            .is_err())
    }

    /// Refuse a name that is one of the repository's own files or directories.
    /// # Arguments
    /// * `parent` - The directory that holds the name.
    /// * `name` - The name.
    /// # Returns
    /// Success when the name is not protected.
    /// # Errors
    /// Refuses a protected name.
    fn refuse_protected_name(&self, parent: &WriteParent, name: &CStr) -> Result<(), StorageError> {
        if self
            .guard
            .is_some_and(|guard| guard.protects_name(parent.0.identity(self.root), name.to_bytes()))
        {
            return Err(StorageError::state("selected repository path is reserved"));
        }
        Ok(())
    }

    /// Hash a regular leaf as it reads it, and hold no more than one buffer of it.
    ///
    /// It refuses a protected leaf before it opens it, and refuses a leaf whose facts
    /// change during the read.
    /// # Arguments
    /// * `parent` - The directory of the path.
    /// * `path` - The path.
    /// # Returns
    /// The native SHA3-256 name of the bytes and the facts of the leaf.
    /// # Errors
    /// Refuses a leaf that is not a regular file, a protected leaf, a change during
    /// the read and failed system calls.
    pub(in crate::storage::repository) fn hash_leaf(
        &self,
        parent: &WriteParent,
        path: &str,
    ) -> Result<(String, Seen), StorageError> {
        let name = leaf_name(path)?;
        let identity = parent.0.identity(self.root);
        let mut file = parent
            .0
            .regular(&name, |seen| self.refuse_reserved(seen, identity))
            .map_err(|error| super::at_path(error, path))?;
        let before = Facts::read(&file)?;
        let mut hash = Hashing(crate::content_hash::Sha3_256::new());
        let total = read_all(&mut file, &mut hash).map_err(failed(path))?;
        hook("hashed", path)?;
        if total != before.size || Facts::read(&file)? != before {
            return Err(StorageError::state(format!(
                "the file {path:?} changed while it was read; nothing was changed; run the command again"
            )));
        }
        Ok((hash.0.finish(), Seen(before)))
    }

    /// Read a regular leaf whole, so that revert and undo can save its bytes before
    /// they replace it.
    ///
    /// It refuses a protected leaf before it opens it, and refuses a leaf whose facts
    /// change during the read. It reads nothing from a leaf larger than `largest`.
    /// # Arguments
    /// * `parent` - The directory of the path.
    /// * `path` - The path.
    /// * `largest` - The most bytes that the caller can save.
    /// # Returns
    /// The bytes and the facts of the leaf, or its size when it is larger than
    /// `largest`.
    /// # Errors
    /// Refuses a leaf that is not a regular file, a protected leaf, a change during
    /// the read and failed system calls.
    pub(in crate::storage::repository) fn read_leaf(
        &self,
        parent: &WriteParent,
        path: &str,
        largest: u64,
    ) -> Result<Result<(Vec<u8>, Seen), u64>, StorageError> {
        let name = leaf_name(path)?;
        let identity = parent.0.identity(self.root);
        let mut file = parent
            .0
            .regular(&name, |seen| self.refuse_reserved(seen, identity))
            .map_err(|error| super::at_path(error, path))?;
        let before = Facts::read(&file)?;
        if before.size > largest {
            return Ok(Err(before.size));
        }
        let mut bytes = Vec::with_capacity(usize::try_from(before.size).unwrap_or(0));
        let total = read_all(&mut file, &mut bytes).map_err(failed(path))?;
        hook("read", path)?;
        if total != before.size || Facts::read(&file)? != before {
            return Err(StorageError::state(format!(
                "the file {path:?} changed while it was read; nothing was changed; run the command again"
            )));
        }
        Ok(Ok((bytes, Seen(before))))
    }

    /// Write a file into place through a temporary file in the same directory.
    ///
    /// It creates the temporary file with `O_EXCL` and no symlink followed, writes
    /// it, gives it its mode and syncs it. It then renames a new file into place by a
    /// rename that refuses a name that exists. A replaced file must still have the
    /// facts in `replace` immediately before the rename. It syncs the directory after
    /// the rename. A new file has mode 0666 less the umask, or 0600 less the umask in a
    /// private pass, and a replaced file keeps its old permission bits, as Fossil's
    /// write in place does. Then it sets the
    /// executable bits as Fossil's `file_setexe` sets them.
    /// # Arguments
    /// * `parent` - The directory of the path.
    /// * `path` - The path.
    /// * `temp` - The name of the temporary file.
    /// * `bytes` - The content.
    /// * `executable` - Whether the file must be executable.
    /// * `replace` - The facts of the file that the write replaces, or `None` for a
    ///   new file.
    /// # Returns
    /// The facts of the file in place, or the conflict that stopped the write. On a
    /// conflict or an error the temporary file is removed and the path is unchanged.
    /// # Errors
    /// Refuses a protected name, a replaced directory of the path and failed system
    /// calls.
    pub(in crate::storage::repository) fn install(
        &self,
        parent: &WriteParent,
        path: &str,
        temp: &CStr,
        bytes: &[u8],
        executable: bool,
        replace: Option<&Seen>,
    ) -> Result<Installed, StorageError> {
        let name = leaf_name(path)?;
        self.refuse_protected_name(parent, &name)?;
        self.refuse_protected_name(parent, temp)?;
        let directory = &parent.0.directory;
        // SAFETY: the descriptor and the name stay live through the call; O_EXCL and
        // O_NOFOLLOW create a new file and never open an existing one or a symlink.
        let fd = check(unsafe {
            libc::openat(
                directory.as_raw_fd(),
                temp.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                libc::c_uint::from(self.file_mode()),
            )
        })
        .map_err(failed(path))?;
        // SAFETY: openat returned a new descriptor that nothing else owns.
        let mut file = unsafe { File::from_raw_fd(fd) };
        let mut renamed = false;
        let result = (|| {
            let created = Facts::read(&file)?;
            let base = match replace {
                Some(seen) => seen.0.mode & 0o7777,
                None => created.mode & 0o7777,
            };
            let mode = set_executable(base, executable);
            // SAFETY: the descriptor is open; fchmod changes only its mode.
            check(unsafe { libc::fchmod(file.as_raw_fd(), mode as libc::mode_t) })
                .map_err(unix::io)?;
            file.write_all(bytes).map_err(unix::io)?;
            file.sync_all().map_err(unix::io)?;
            hook("temp", path)?;
            parent.0.recheck_edges()?;
            match replace {
                Some(seen) => {
                    let Some(stat) = present(unix::entry_stat(directory, &name), path)? else {
                        return Ok(Installed::Conflict(format!(
                            "the file {path:?} went away during the command"
                        )));
                    };
                    let now = Facts::from_stat(&stat);
                    if now != seen.0 {
                        return Ok(Installed::Conflict(format!(
                            "the file {path:?} changed during the command"
                        )));
                    }
                    self.refuse_reserved(&now, parent.0.identity(self.root))?;
                    let fd = directory.as_raw_fd();
                    // SAFETY: the descriptor and both names stay live through the call.
                    check(unsafe { libc::renameat(fd, temp.as_ptr(), fd, name.as_ptr()) })
                        .map_err(unix::io)?;
                }
                None => match rename_new(directory, temp, &name) {
                    Ok(()) => (),
                    Err(error) if error.raw_os_error() == Some(libc::EEXIST) => {
                        return Ok(Installed::Conflict(format!(
                            "an untracked entry appeared at {path:?} during the command"
                        )));
                    }
                    other => other.map_err(unix::io)?,
                },
            }
            renamed = true;
            directory.sync_all().map_err(unix::io)?;
            hook("placed", path)?;
            let placed = Facts::from_stat(&unix::entry_stat(directory, &name).map_err(unix::io)?);
            if (placed.device, placed.inode) != (created.device, created.inode) {
                return Ok(Installed::Conflict(format!(
                    "the file {path:?} was replaced during the command"
                )));
            }
            Ok(Installed::Done(Seen(placed)))
        })();
        if !renamed {
            let _ = unlink_at(directory, temp, 0);
        }
        result.map_err(|error| super::at_path(error, path))
    }

    /// Remove a regular file that still has the facts that the caller checked.
    /// # Arguments
    /// * `parent` - The directory of the path.
    /// * `path` - The path.
    /// * `seen` - The facts that the caller checked.
    /// # Returns
    /// `None` when the file is gone, or the conflict that kept it.
    /// # Errors
    /// Refuses a protected file, a replaced directory of the path and failed system
    /// calls.
    pub(in crate::storage::repository) fn remove_leaf(
        &self,
        parent: &WriteParent,
        path: &str,
        seen: &Seen,
    ) -> Result<Option<String>, StorageError> {
        let name = leaf_name(path)?;
        self.refuse_protected_name(parent, &name)?;
        let Some(stat) = present(unix::entry_stat(&parent.0.directory, &name), path)? else {
            return Ok(None);
        };
        let now = Facts::from_stat(&stat);
        if now != seen.0 {
            return Ok(Some(format!(
                "the file {path:?} changed during the command"
            )));
        }
        self.refuse_reserved(&now, parent.0.identity(self.root))?;
        parent.0.recheck_edges()?;
        present(unlink_at(&parent.0.directory, &name, 0), path)?;
        parent.0.directory.sync_all().map_err(unix::io)?;
        Ok(None)
    }

    /// Remove a directory of the checkout when it is empty.
    ///
    /// It never removes the root, the directory of the database or the `.gossil`
    /// directory, and it removes nothing that is not an empty directory.
    /// # Arguments
    /// * `path` - The path of the directory.
    /// # Returns
    /// Whether nothing is at the path now.
    /// # Errors
    /// Refuses failed system calls other than a directory that is not empty.
    pub(in crate::storage::repository) fn remove_directory(
        &self,
        path: &str,
    ) -> Result<bool, StorageError> {
        let parent = match self.parent_for_write(path, false)? {
            Ok(parent) => parent,
            Err(_) => return Ok(false),
        };
        let name = leaf_name(path)?;
        let Some(stat) = present(unix::entry_stat(&parent.0.directory, &name), path)? else {
            return Ok(true);
        };
        let facts = Facts::from_stat(&stat);
        if Kind::of(stat.st_mode) != Kind::Directory
            || self
                .guard
                .is_some_and(|guard| guard.protects_directory((facts.device, facts.inode)))
        {
            return Ok(false);
        }
        let removed = unlink_at(&parent.0.directory, &name, libc::AT_REMOVEDIR);
        // A directory that holds an entry, or is no longer a directory, stays.
        if removed.as_ref().is_err_and(|error| {
            matches!(
                error.raw_os_error(),
                Some(libc::ENOTEMPTY | libc::EEXIST | libc::ENOTDIR)
            )
        }) {
            return Ok(false);
        }
        present(removed, path)?;
        parent.0.directory.sync_all().map_err(unix::io)?;
        Ok(true)
    }

    /// Set the executable bits of a regular file that still has the facts that the
    /// caller checked, as Fossil's `file_setexe` sets them.
    ///
    /// Before the `fchmod`, the call checks that each directory of the path is still
    /// the directory that [`Pass::parent_for_write`] opened, as [`Pass::install`] and
    /// [`Pass::remove_leaf`] do.
    /// # Arguments
    /// * `parent` - The directory of the path.
    /// * `path` - The path.
    /// * `seen` - The facts that the caller checked.
    /// * `executable` - Whether the file must be executable.
    /// # Returns
    /// The new facts, or the conflict that kept the file as it was.
    /// # Errors
    /// Refuses a protected file, a replaced directory of the path and failed system
    /// calls.
    pub(in crate::storage::repository) fn set_mode(
        &self,
        parent: &WriteParent,
        path: &str,
        seen: &Seen,
        executable: bool,
    ) -> Result<Result<Seen, String>, StorageError> {
        let name = leaf_name(path)?;
        self.refuse_protected_name(parent, &name)?;
        let identity = parent.0.identity(self.root);
        let file = match parent.0.regular(&name, |now| {
            if now != &seen.0 {
                return Err(StorageError::state("changed"));
            }
            self.refuse_reserved(now, identity)
        }) {
            Ok(file) => file,
            Err(error) if error.operation == "changed" => {
                return Ok(Err(format!("the file {path:?} changed during the command")));
            }
            Err(error) => return Err(super::at_path(error, path)),
        };
        let mode = set_executable(seen.0.mode & 0o7777, executable);
        // Each directory of the path must still be where it was, as for a write.
        parent.0.recheck_edges()?;
        // SAFETY: the descriptor is open; fchmod changes only its mode.
        check(unsafe { libc::fchmod(file.as_raw_fd(), mode as libc::mode_t) })
            .map_err(failed(path))?;
        file.sync_all().map_err(unix::io)?;
        Ok(Ok(Seen(Facts::read(&file)?)))
    }

    /// Say whether a directory holds an entry of a name, with no symlink followed.
    /// # Arguments
    /// * `parent` - The directory.
    /// * `name` - The name.
    /// # Returns
    /// Whether an entry of any kind has the name.
    /// # Errors
    /// Refuses a failed lookup.
    pub(in crate::storage::repository) fn holds_name(
        &self,
        parent: &WriteParent,
        name: &CStr,
    ) -> Result<bool, StorageError> {
        Ok(unix::entry_stat_if_present(&parent.0.directory, name)?.is_some())
    }

    /// Remove a temporary file that an earlier run of the same update left.
    ///
    /// It removes the file only when it is a regular file with one name, and its
    /// bytes are a prefix of the content that the update writes. So it can only be
    /// the file that the update began.
    /// # Arguments
    /// * `parent` - The directory of the temporary file.
    /// * `temp` - Its name.
    /// * `content` - The content that the update writes at the path.
    /// # Returns
    /// Whether no temporary file is left.
    /// # Errors
    /// Refuses a protected file and failed system calls.
    pub(in crate::storage::repository) fn clear_temp(
        &self,
        parent: &WriteParent,
        temp: &CStr,
        content: &[u8],
    ) -> Result<bool, StorageError> {
        let Some(stat) = present(
            unix::entry_stat(&parent.0.directory, temp),
            &temp.to_string_lossy(),
        )?
        else {
            return Ok(true);
        };
        let facts = Facts::from_stat(&stat);
        if Kind::of(stat.st_mode) != Kind::File
            || facts.links != 1
            || facts.size > content.len() as u64
        {
            return Ok(false);
        }
        let identity = parent.0.identity(self.root);
        let mut file = parent
            .0
            .regular(temp, |seen| self.refuse_reserved(seen, identity))?;
        let mut prefix = Prefix {
            content,
            offset: 0,
            same: true,
        };
        read_all(&mut file, &mut prefix).map_err(unix::io)?;
        if !prefix.same {
            return Ok(false);
        }
        present(
            unlink_at(&parent.0.directory, temp, 0),
            &temp.to_string_lossy(),
        )?;
        parent.0.directory.sync_all().map_err(unix::io)?;
        Ok(true)
    }

    /// Say whether a directory holds only regular files from an allowed set, and
    /// directories that hold only such files.
    ///
    /// A directory below counts only when it is above an allowed file, so the
    /// removal of the allowed files and of their directories empties it. An empty
    /// directory of its own is an untracked entry.
    /// # Arguments
    /// * `path` - The path of the directory.
    /// * `allowed` - The paths of the files that may be in it.
    /// * `depth` - The most levels to look into.
    /// # Returns
    /// Whether every entry below the directory is allowed.
    /// # Errors
    /// Refuses failed system calls.
    pub(in crate::storage::repository) fn holds_only(
        &self,
        path: &str,
        allowed: &std::collections::BTreeSet<String>,
        depth: usize,
    ) -> Result<bool, StorageError> {
        if depth == 0 {
            return Ok(false);
        }
        let directory = match self.root.directory_within(path) {
            Ok(directory) => directory,
            Err(_) => return Ok(false),
        };
        for entry in unix::entries(&directory, |_| Ok(()))? {
            let Ok(name) = std::str::from_utf8(&entry.name) else {
                return Ok(false);
            };
            let below = format!("{path}/{name}");
            let fine = match entry.kind {
                Kind::File => allowed.contains(&below),
                Kind::Directory => {
                    let prefix = format!("{below}/");
                    allowed
                        .range(prefix.clone()..)
                        .next()
                        .is_some_and(|first| first.starts_with(&prefix))
                        && self.holds_only(&below, allowed, depth - 1)?
                }
                _ => false,
            };
            if !fine {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
#[path = "../../../../../tests/support/storage_checkout_write.rs"]
mod tests;
