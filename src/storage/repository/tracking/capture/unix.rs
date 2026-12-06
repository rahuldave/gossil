//! No-follow descriptor capture extracted narrowly from the native checkout donor.
//!
//! ## Recommendations
//! Retain descriptor ancestry and recheck every captured object before the SQL commit.
use super::StorageError;
use std::{
    ffi::{CStr, CString},
    fs::File,
    io::Read,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::MetadataExt,
    },
    path::{Component, Path, PathBuf},
};
/// Identity and metadata used to detect replacement and changes across a read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Facts {
    /// Actual descriptor device number.
    pub device: u64,
    /// Actual descriptor inode number.
    pub inode: u64,
    /// Complete native stat mode bits.
    pub mode: u32,
    /// Actual stat byte length checked before allocation.
    pub size: u64,
    /// Native modification time in whole seconds.
    pub mtime: i64,
    /// Modification subsecond component used to reject read races.
    pub mtime_ns: i64,
    /// Native change time in whole seconds.
    pub ctime: i64,
    /// Change subsecond component used to reject read races.
    pub ctime_ns: i64,
    /// The number of names of the object. A new name also changes the change time.
    pub links: u64,
}
impl Facts {
    /// Give the inode and the change time, which a rename into place changes.
    /// # Returns
    /// The identity, or `None` when the change time does not fit.
    pub(super) fn identity(&self) -> Option<crate::storage::repository::signature::Identity> {
        crate::storage::repository::signature::Identity::from_stat(
            self.inode,
            self.ctime,
            self.ctime_ns,
        )
    }
    /// Read metadata from an already open descriptor.
    /// # Errors
    /// Returns the original descriptor metadata error.
    /// # Arguments
    /// * `file` - Open descriptor whose metadata or content this operation uses.
    /// # Returns
    /// Device, inode, mode, size and modification/change timestamps read from the descriptor.
    pub(super) fn read(file: &File) -> Result<Self, StorageError> {
        let m = file.metadata().map_err(io)?;
        Ok(Self {
            device: m.dev(),
            inode: m.ino(),
            mode: m.mode(),
            size: m.size(),
            mtime: m.mtime(),
            mtime_ns: m.mtime_nsec(),
            ctime: m.ctime(),
            ctime_ns: m.ctime_nsec(),
            links: m.nlink(),
        })
    }
    /// Read the facts of a `stat` record, as [`Facts::read`] reads them from a
    /// descriptor.
    /// # Arguments
    /// * `stat` - The record of `fstat` or `fstatat`.
    /// # Returns
    /// The same facts that [`Facts::read`] gives for a descriptor of the object.
    // The casts match `MetadataExt`, which `Facts::read` uses; the types differ by
    // platform, and `dev_t` is signed on macOS.
    #[allow(
        clippy::unnecessary_cast,
        clippy::cast_sign_loss,
        clippy::useless_conversion,
        reason = "the types differ by platform"
    )]
    pub(super) fn from_stat(stat: &libc::stat) -> Self {
        Self {
            device: stat.st_dev as u64,
            inode: stat.st_ino as u64,
            mode: u32::from(stat.st_mode),
            size: stat.st_size as u64,
            mtime: stat.st_mtime as i64,
            mtime_ns: stat.st_mtime_nsec as i64,
            ctime: stat.st_ctime as i64,
            ctime_ns: stat.st_ctime_nsec as i64,
            links: stat.st_nlink as u64,
        }
    }
    /// Compare the device and inode, and nothing else.
    /// # Arguments
    /// * `other` - The facts to compare with.
    /// # Returns
    /// Whether both facts name the same object.
    pub(super) fn same_identity(&self, other: &Self) -> bool {
        (self.device, self.inode) == (other.device, other.inode)
    }
    /// Compare the stable object identity, independent of mutable directory timestamps.
    /// # Arguments
    /// * `other` - Metadata facts whose device, inode and filesystem type are compared.
    /// # Returns
    /// Whether device, inode and filesystem type match, ignoring mutable timestamps and other mode bits.
    fn same_object(&self, other: &Self) -> bool {
        self.device == other.device
            && self.inode == other.inode
            && u64::from(self.mode) & u64::from(libc::S_IFMT)
                == u64::from(other.mode) & u64::from(libc::S_IFMT)
    }
}
/// Retain the registered root descriptor and identities of its absolute ancestry.
pub(in crate::storage::repository) struct OpenedRoot {
    /// Owned descriptor of the exact registered directory.
    directory: File,
    /// Canonical spelling reopened during reachability checks.
    path: PathBuf,
    /// Root and ancestor identities retained from the first traversal.
    chain: Vec<Facts>,
}
/// A parent descriptor plus all open ancestry edges used to reach it.
pub(super) struct Parent {
    /// Owned root or parent directory descriptor.
    pub(super) directory: File,
    /// Each opened parent edge and child identity for reachability rechecks.
    edges: Vec<(File, CString, Facts)>,
}
/// Preserve a filesystem failure as a storage error.
/// # Arguments
/// * `error` - Original filesystem error retained as the cause.
/// # Returns
/// Storage error naming the failed checkout filesystem syscall.
pub(super) fn io(error: std::io::Error) -> StorageError {
    StorageError::caused("checkout filesystem syscall failed", error)
}
/// Convert exact pathname bytes to a native syscall argument.
/// # Errors
/// Returns an error when the bytes contain NUL.
/// # Arguments
/// * `value` - Exact native pathname bytes for one syscall argument.
/// # Returns
/// NUL-terminated owned pathname preserving the input bytes.
pub(super) fn name(value: &[u8]) -> Result<CString, StorageError> {
    CString::new(value).map_err(|e| StorageError::caused("NUL in checkout path", e))
}
/// Open one exactly spelled directory edge without following its final symlink.
/// # Errors
/// Returns syscall, descriptor metadata or exact-spelling failures.
/// # Arguments
/// * `parent` - Open descriptor of the directory containing the child.
/// * `child` - Exact NUL-terminated child directory name.
/// # Returns
/// Owned read-only directory descriptor with matching basename spelling.
fn directory_at(parent: &File, child: &CStr) -> Result<File, StorageError> {
    let file = open_directory(parent, child).map_err(io)?;
    exact_spelling(&file, child)?;
    Ok(file)
}
/// Open a directory for lookups only, so that the open needs search permission and
/// not read permission.
///
/// Linux opens it with `O_PATH`, and other systems with `O_SEARCH`, each with
/// `O_DIRECTORY`, which refuses a path that names a file. The descriptor can give its
/// own metadata and serve as the directory of `fstatat`, but it cannot list the
/// entries of the directory.
/// # Arguments
/// * `path` - Path of the directory.
/// # Returns
/// The descriptor.
/// # Errors
/// Returns the error of the open.
pub(super) fn search_directory(path: &std::path::Path) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let flags = libc::O_PATH | libc::O_DIRECTORY;
    // O_DIRECTORY refuses a file, so that the open never takes a descriptor of the
    // database.
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let flags = libc::O_SEARCH | libc::O_DIRECTORY;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(flags)
        .open(path)
}

/// Open one entry of an open directory as a directory for lookups only, with no
/// symlink followed.
///
/// As for [`search_directory`], the open needs search permission on the entry and not
/// read permission.
/// # Arguments
/// * `parent` - Open descriptor of the directory that holds the entry.
/// * `child` - The name of the entry.
/// # Returns
/// The descriptor.
/// # Errors
/// Returns the original `openat` error: `ENOENT` for an absent entry, and `ENOTDIR` or
/// `ELOOP` for a file or a symlink.
pub(super) fn search_directory_at(parent: &File, child: &CStr) -> std::io::Result<File> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let flags = libc::O_SEARCH | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: the borrowed parent and child stay live through openat, which creates
    // nothing and follows no final symlink.
    let fd = unsafe { libc::openat(parent.as_raw_fd(), child.as_ptr(), flags) };
    if fd < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        // SAFETY: openat returned a new descriptor that nothing else owns.
        Ok(unsafe { File::from_raw_fd(fd) })
    }
}

/// Open one directory edge without following its final symlink, and keep the raw error.
/// # Arguments
/// * `parent` - Open descriptor of the directory containing the child.
/// * `child` - Exact NUL-terminated child directory name.
/// # Returns
/// Owned read-only directory descriptor, before any spelling check.
/// # Errors
/// Returns the original `openat` error, such as `ENOENT` for an absent child.
pub(super) fn open_directory(parent: &File, child: &CStr) -> std::io::Result<File> {
    // SAFETY: Borrowed parent and child CStr stay live through openat; DIRECTORY and NOFOLLOW
    // request a directory without following its final symlink.
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            child.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        // SAFETY: openat returned a nonnegative, newly owned descriptor; this is its only
        // transfer into File, which closes it on every later error path.
        Ok(unsafe { File::from_raw_fd(fd) })
    }
}
/// Give the mode of one directory entry, without following a symlink.
/// # Arguments
/// * `parent` - The open directory that holds the entry.
/// * `child` - The name of the entry.
/// # Returns
/// The `st_mode` of the entry.
/// # Errors
/// Returns the error of `fstatat`.
fn entry_mode(parent: &File, child: &CStr) -> std::io::Result<libc::mode_t> {
    entry_stat(parent, child).map(|stat| stat.st_mode)
}
/// The kind of one directory entry, as `lstat` gives it, with no symlink followed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// A directory.
    Directory,
    /// A regular file.
    File,
    /// A symbolic link, whatever it names.
    Symlink,
    /// Any other object, such as a FIFO, a socket or a device.
    Other,
}
impl Kind {
    /// Classify a `st_mode`.
    /// # Arguments
    /// * `mode` - The mode of the entry.
    /// # Returns
    /// The kind that the type bits of the mode give.
    pub(super) fn of(mode: libc::mode_t) -> Self {
        match mode & libc::S_IFMT {
            libc::S_IFDIR => Self::Directory,
            libc::S_IFREG => Self::File,
            libc::S_IFLNK => Self::Symlink,
            _ => Self::Other,
        }
    }
}
/// One entry of a directory that a walk reads.
#[derive(Clone, Debug)]
pub(super) struct Entry {
    /// The exact bytes of the name of the entry.
    pub(super) name: Vec<u8>,
    /// The kind of the entry, with no symlink followed.
    pub(super) kind: Kind,
    /// The device of the entry.
    pub(super) device: u64,
    /// The inode of the entry.
    pub(super) inode: u64,
    /// The number of names of the entry.
    pub(super) links: u64,
}
/// Read the status of one directory entry, without following a symlink.
/// # Arguments
/// * `parent` - The open directory that holds the entry.
/// * `child` - The name of the entry.
/// # Returns
/// The `stat` record of the entry.
/// # Errors
/// Returns the error of `fstatat`.
pub(super) fn entry_stat(parent: &File, child: &CStr) -> std::io::Result<libc::stat> {
    let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: the descriptor and the name stay live through the call, and fstatat
    // writes one whole stat record into the buffer when it returns 0.
    let result = unsafe {
        libc::fstatat(
            parent.as_raw_fd(),
            child.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if result != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: fstatat returned 0, so it wrote the whole record.
    Ok(unsafe { stat.assume_init() })
}
/// Set `errno` to 0, so that a later null result of `readdir` tells the end of the
/// directory from an error.
fn clear_errno() {
    // SAFETY: each function gives the address of the errno of this thread, which
    // stays valid while the thread runs.
    #[cfg(target_os = "linux")]
    unsafe {
        *libc::__errno_location() = 0;
    }
    // SAFETY: as above, for the macOS name of the same function.
    #[cfg(target_os = "macos")]
    unsafe {
        *libc::__error() = 0;
    }
}
/// Stat one entry of an open directory, with no symlink followed, and give `None`
/// for an absent entry.
/// # Arguments
/// * `parent` - The open directory.
/// * `child` - The name of the entry.
/// # Returns
/// The `stat` record, or `None` when no entry has the name.
/// # Errors
/// Refuses each failure of `fstatat` other than `ENOENT`.
pub(super) fn entry_stat_if_present(
    parent: &File,
    child: &CStr,
) -> Result<Option<libc::stat>, StorageError> {
    match entry_stat(parent, child) {
        Ok(stat) => Ok(Some(stat)),
        Err(error) if error.raw_os_error() == Some(libc::ENOENT) => Ok(None),
        Err(error) => Err(io(error)),
    }
}
/// Give the size of the file that one entry of an open directory names, after
/// a final symlink, as Fossil's `file_size` gives it.
///
/// Like `file_size`, it gives `None` for each failure, such as an absent entry, a
/// symlink that leads nowhere, a symlink loop or a target that it cannot look up.
/// # Arguments
/// * `parent` - The open directory.
/// * `child` - The name of the entry.
/// # Returns
/// The size in bytes, or `None` when the lookup fails.
fn followed_size(parent: &File, child: &CStr) -> Option<libc::off_t> {
    let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: the descriptor and the name stay live through the call, and fstatat
    // writes one whole stat record into the buffer when it returns 0.
    let result = unsafe { libc::fstatat(parent.as_raw_fd(), child.as_ptr(), stat.as_mut_ptr(), 0) };
    // SAFETY: fstatat returned 0, so it wrote the whole record.
    (result == 0).then(|| unsafe { stat.assume_init() }.st_size)
}
/// Tell the end of a directory from a failed read, after `readdir` gave no record.
/// # Arguments
/// * `error` - The error that `errno` held after the call.
/// # Returns
/// Success at the end of the directory, when `errno` is still 0 or holds no code.
/// # Errors
/// Refuses a nonzero `errno`, which means the read failed.
pub(super) fn read_end(error: std::io::Error) -> Result<(), StorageError> {
    match error.raw_os_error() {
        Some(0) | None => Ok(()),
        Some(_) => Err(io(error)),
    }
}
/// Read every entry of an open directory, with the `lstat` facts of each.
///
/// The names `.` and `..` are left out. An entry that goes away between the read of
/// the directory and its `lstat` is left out too, as if the read came after.
///
/// It calls `charge` with the name of each entry before it keeps the entry, so a
/// work allowance refuses a huge directory while the read runs, before its list grows
/// past the allowance.
/// # Arguments
/// * `directory` - An open directory. The read uses a new descriptor of the same
///   open directory, and starts from its first entry.
/// * `charge` - Takes the name of each entry, and refuses the read when the work
///   allowance runs out.
/// # Returns
/// The entries, in the order of the directory.
/// # Errors
/// Refuses a failure of `dup`, `fdopendir`, `readdir` or `fstatat`, other than an
/// entry that went away, and each refusal of `charge`.
pub(super) fn entries(
    directory: &File,
    mut charge: impl FnMut(&[u8]) -> Result<(), StorageError>,
) -> Result<Vec<Entry>, StorageError> {
    use std::os::fd::IntoRawFd;
    let fd = directory.try_clone().map_err(io)?.into_raw_fd();
    // SAFETY: fd is a new descriptor that nothing else owns; on success the stream
    // owns it and closedir closes it, and on failure it is closed here.
    let stream = unsafe { libc::fdopendir(fd) };
    if stream.is_null() {
        let error = std::io::Error::last_os_error();
        // SAFETY: fdopendir failed, so fd is still owned here and is closed once.
        unsafe { libc::close(fd) };
        return Err(io(error));
    }
    /// Close the stream on every path out of the read.
    struct Stream(*mut libc::DIR);
    impl Drop for Stream {
        fn drop(&mut self) {
            // SAFETY: the pointer came from a successful fdopendir and is closed once.
            unsafe { libc::closedir(self.0) };
        }
    }
    let stream = Stream(stream);
    // The new descriptor shares its offset with `directory`, so start from the top.
    // SAFETY: the stream is open.
    unsafe { libc::rewinddir(stream.0) };
    let mut result = Vec::new();
    loop {
        clear_errno();
        // SAFETY: the stream is open; the record stays valid until the next readdir.
        let entry = unsafe { libc::readdir(stream.0) };
        if entry.is_null() {
            read_end(std::io::Error::last_os_error())?;
            break;
        }
        // SAFETY: readdir returned a record whose d_name is NUL-terminated.
        let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
        if matches!(name.to_bytes(), b"." | b"..") {
            continue;
        }
        charge(name.to_bytes())?;
        // An entry removed since readdir gave it is left out.
        result.extend(entry_stat_if_present(directory, name)?.map(|stat| {
            // The casts match `MetadataExt::dev` and `ino`, which [`Facts`] uses;
            // `dev_t` is signed on macOS.
            #[allow(clippy::unnecessary_cast, reason = "the types differ by platform")]
            let (device, inode, links) =
                (stat.st_dev as u64, stat.st_ino as u64, stat.st_nlink as u64);
            Entry {
                name: name.to_bytes().to_vec(),
                kind: Kind::of(stat.st_mode),
                device,
                inode,
                links,
            }
        }));
    }
    Ok(result)
}
/// Say whether a directory is the root of another checkout, which a walk leaves out.
///
/// A directory is such a root when it holds a `.gossil` directory, or an entry
/// `_FOSSIL_`, `.fslckout` or `.fos` of at least 1,024 bytes, as in
/// `vfile_top_of_checkout` of Fossil's `vfile.c`. As in Fossil, the size is
/// the size that `stat` gives, after any symlink. So an entry of any type counts, a
/// directory too, and an entry whose lookup fails does not. A `.gossil` symlink
/// does not count.
/// # Arguments
/// * `directory` - The open directory.
/// # Returns
/// Whether the directory holds the database of a checkout.
/// # Errors
/// Refuses a failure of the lookup of `.gossil` other than an absent name.
pub(super) fn top_of_checkout(directory: &File) -> Result<bool, StorageError> {
    if entry_stat_if_present(directory, &name(b".gossil")?)?
        .is_some_and(|stat| Kind::of(stat.st_mode) == Kind::Directory)
    {
        return Ok(true);
    }
    for child in [&b"_FOSSIL_"[..], b".fslckout", b".fos"] {
        // The lookup reads no byte.
        if followed_size(directory, &name(child)?).is_some_and(|size| size >= 1024) {
            return Ok(true);
        }
    }
    Ok(false)
}
/// Open one directory entry of an open directory, without following a symlink.
/// # Arguments
/// * `parent` - The open directory.
/// * `child` - The exact name of the entry.
/// # Returns
/// The open child directory.
/// # Errors
/// Refuses a name with NUL, a symlink or other non-directory, a spelling mismatch
/// and filesystem failures.
pub(super) fn child_directory(parent: &File, child: &[u8]) -> Result<File, StorageError> {
    directory_at(parent, &name(child)?)
}
/// Say whether an error of a lookup means that nothing is at the path.
/// # Arguments
/// * `error` - The error of an `openat` or `fstatat` call.
/// # Returns
/// Whether the call failed with `ENOENT`, or with `ENOTDIR` because a directory of the
/// path is now a file. A caller that opens a directory checks first that the entry is
/// not a symlink, which also gives `ENOTDIR` on Linux.
fn absent(error: &std::io::Error) -> bool {
    matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR))
}
/// Traverse a bounded normalized absolute path and retain each directory identity.
/// # Errors
/// Refuses invalid paths, symlink edges, spelling mismatches and filesystem failures.
/// # Arguments
/// * `path` - Normalized absolute directory pathname below the platform path ceiling.
/// # Returns
/// Opened final directory and facts for the filesystem root and each traversed ancestor.
fn absolute(path: &Path) -> Result<(File, Vec<Facts>), StorageError> {
    if path.as_os_str().as_encoded_bytes().len() > libc::PATH_MAX as usize {
        return Err(StorageError::state(
            "registered root exceeds platform path ceiling",
        ));
    }
    if !path.is_absolute() {
        return Err(StorageError::state("registered root must be absolute"));
    }
    let mut current = File::open("/").map_err(io)?;
    let mut chain = vec![Facts::read(&current)?];
    for part in path.components() {
        match part {
            Component::RootDir => {}
            Component::Normal(value) => {
                use std::os::unix::ffi::OsStrExt;
                current = directory_at(&current, &name(value.as_bytes())?)?;
                chain.push(Facts::read(&current)?);
            }
            _ => return Err(StorageError::state("registered root is not normalized")),
        }
    }
    Ok((current, chain))
}
impl OpenedRoot {
    /// Bound complete path traversal, rechecks and platform pathname buffers.
    /// # Arguments
    /// * `path` - Validated relative path.
    /// * `protected` - Number of provider/sidecar metadata observations.
    /// # Returns
    /// Conservative retained and temporary allocation work before traversal begins.
    /// # Errors
    /// Refuses arithmetic overflow.
    pub(super) fn capture_work_bytes(
        &self,
        path: &str,
        protected: usize,
    ) -> Result<usize, StorageError> {
        self.chain
            .len()
            .checked_add(path.split('/').count())
            .and_then(|n| n.checked_add(protected))
            .and_then(|n| n.checked_add(4))
            .and_then(|n| n.checked_mul((libc::PATH_MAX as usize).saturating_add(1024)))
            .and_then(|n| n.checked_mul(8))
            .and_then(|n| n.checked_add(path.len()))
            .and_then(|n| n.checked_add(self.path.as_os_str().as_encoded_bytes().len()))
            .ok_or_else(|| StorageError::state("recording traversal work overflow"))
    }

    /// Bind an absolute root descriptor to its registered device and inode.
    /// # Errors
    /// Refuses traversal failures and a changed root identity.
    /// # Arguments
    /// * `path` - Canonical absolute root pathname.
    /// * `device` - Registered filesystem device number.
    /// * `inode` - Registered directory inode number.
    /// # Returns
    /// Root descriptor, canonical spelling and ancestry authenticated against registration.
    pub(super) fn open(path: &Path, device: u64, inode: u64) -> Result<Self, StorageError> {
        let (directory, chain) = absolute(path)?;
        let facts = Facts::read(&directory)?;
        if facts.device != device || facts.inode != inode {
            return Err(StorageError::state("registered root identity changed"));
        }
        Ok(Self {
            directory,
            path: path.to_owned(),
            chain,
        })
    }
    /// Borrow the held descriptor of the root.
    /// # Returns
    /// The descriptor that matched the registration when the root opened.
    pub(super) fn descriptor(&self) -> &File {
        &self.directory
    }
    /// Give the device and inode of the held root.
    /// # Returns
    /// The identity that the root had when it opened.
    pub(super) fn identity(&self) -> (u64, u64) {
        // `absolute` gives at least the facts of `/`, and the last are those of the root.
        self.chain
            .last()
            .map_or((0, 0), |facts| (facts.device, facts.inode))
    }
    /// Give the canonical path of the root.
    /// # Returns
    /// The path that the root opened at.
    pub(super) fn path(&self) -> &Path {
        &self.path
    }
    /// Reopen the absolute ancestry and compare every retained object identity.
    /// # Errors
    /// Refuses replaced ancestors, a replaced root and filesystem failures.
    /// # Returns
    /// Success when the reopened root and complete ancestry retain their identities.
    pub(super) fn recheck(&self) -> Result<(), StorageError> {
        let (file, chain) = absolute(&self.path)?;
        if chain.len() != self.chain.len()
            || chain
                .iter()
                .zip(&self.chain)
                .any(|(a, b)| !a.same_object(b))
            || !Facts::read(&file)?.same_object(&Facts::read(&self.directory)?)
        {
            return Err(StorageError::state("registered root or ancestor replaced"));
        }
        Ok(())
    }
    /// Say whether anything is at a tracked path, without following a symlink.
    ///
    /// It walks the directories of the path from the root, as a capture does, and looks
    /// at the leaf with `fstatat` and `AT_SYMLINK_NOFOLLOW`. It reads no byte and does
    /// not check the identity of the root again. A leaf of any kind counts as present,
    /// so the capture that follows gives its own refusal of a symlink or a directory.
    /// # Arguments
    /// * `path` - Already validated relative file path.
    /// # Returns
    /// `false` when a directory of the path or the leaf is absent, or when a directory
    /// of the path is now a file, and `true` otherwise.
    /// # Errors
    /// Refuses every other filesystem failure, such as a symlink in place of a
    /// directory of the path or a denied search.
    pub(super) fn holds(&self, path: &str) -> Result<bool, StorageError> {
        let mut current = self.directory.try_clone().map_err(io)?;
        let (directories, leaf) = path.rsplit_once('/').unwrap_or(("", path));
        let mut walked = 0;
        for part in directories.split('/').filter(|part| !part.is_empty()) {
            walked += part.len() + 1;
            let child = name(part.as_bytes())?;
            current = match open_directory(&current, &child) {
                Ok(next) => next,
                // Linux gives ENOTDIR for a symlink too, under O_NOFOLLOW, and macOS
                // gives ELOOP, so look at the entry before calling it a file in place of
                // a directory.
                Err(error) if matches!(error.raw_os_error(), Some(libc::ENOTDIR | libc::ELOOP)) => {
                    return match entry_mode(&current, &child) {
                        Ok(mode) if mode & libc::S_IFMT == libc::S_IFLNK => {
                            let folder = path.get(..walked - 1).unwrap_or(path);
                            Err(StorageError::caused(
                                format!(
                                    "{folder:?} is a symlink, and gossil follows no symlink to a folder, so it cannot look at {path:?}"
                                ),
                                error,
                            ))
                        }
                        Ok(_) if error.raw_os_error() == Some(libc::ENOTDIR) => Ok(false),
                        _ => Err(io(error)),
                    };
                }
                Err(error) if absent(&error) => return Ok(false),
                Err(error) => return Err(io(error)),
            };
        }
        match entry_mode(&current, &name(leaf.as_bytes())?) {
            Ok(_) => Ok(true),
            Err(error) if absent(&error) => Ok(false),
            Err(error) => Err(io(error)),
        }
    }
    /// Open the `.gossil` directory of the checkout from the held root for lookups
    /// only, with no symlink followed.
    ///
    /// The open needs search permission on `.gossil`, and not read permission.
    /// # Returns
    /// The open directory, or `None` when nothing is there, or when the entry is a
    /// symlink or not a directory. In each of these cases the checkout has no locator.
    /// # Errors
    /// Refuses every other filesystem failure.
    pub(super) fn locator_directory(&self) -> Result<Option<File>, StorageError> {
        match search_directory_at(&self.directory, &name(b".gossil")?) {
            Ok(directory) => Ok(Some(directory)),
            Err(error)
                if matches!(
                    error.raw_os_error(),
                    Some(libc::ENOENT | libc::ENOTDIR | libc::ELOOP)
                ) =>
            {
                Ok(None)
            }
            Err(error) => Err(io(error)),
        }
    }
    /// Give the device and inode of one entry of the root, with no symlink followed.
    /// # Arguments
    /// * `child` - The name of the entry.
    /// # Returns
    /// The device and inode, or `None` when no entry has the name.
    /// # Errors
    /// Refuses a lookup that fails for a reason other than an absent entry.
    pub(super) fn entry_identity(&self, child: &[u8]) -> Result<Option<(u64, u64)>, StorageError> {
        // The casts match `MetadataExt::dev` and `ino`. `dev_t` is signed on macOS.
        #[allow(clippy::unnecessary_cast, reason = "the types differ by platform")]
        Ok(entry_stat_if_present(&self.directory, &name(child)?)?
            .map(|stat| (stat.st_dev as u64, stat.st_ino as u64)))
    }
    /// Give the kind of the entry at a path, without following a symlink.
    /// # Arguments
    /// * `path` - Already validated relative path.
    /// # Returns
    /// The kind of the entry, or `None` when nothing is at the path.
    /// # Errors
    /// Refuses an absent directory of the path, a symlink or a file in its place, and
    /// other filesystem failures.
    pub(super) fn kind_within(&self, path: &str) -> Result<Option<Kind>, StorageError> {
        let parent = self.parent_within(path)?;
        let leaf = name(path.rsplit('/').next().unwrap_or(path).as_bytes())?;
        Ok(entry_stat_if_present(&parent.directory, &leaf)?.map(|stat| Kind::of(stat.st_mode)))
    }
    /// Open a directory of the checkout from the held root, with no symlink followed.
    /// # Arguments
    /// * `path` - Already validated relative path of the directory, or `""` for the root.
    /// # Returns
    /// The open directory.
    /// # Errors
    /// Refuses a symlink or other non-directory on the path, a spelling mismatch and
    /// filesystem failures.
    pub(super) fn directory_within(&self, path: &str) -> Result<File, StorageError> {
        if path.is_empty() {
            return self.directory.try_clone().map_err(io);
        }
        let parent = self.parent_within(path)?;
        directory_at(
            &parent.directory,
            &name(path.rsplit('/').next().unwrap_or(path).as_bytes())?,
        )
    }
    /// Retain no-follow directory edges for an already validated relative file path.
    /// # Errors
    /// Refuses root changes, invalid syscall names and parent traversal failures.
    /// # Arguments
    /// * `path` - Already validated relative file path whose final component is excluded.
    /// # Returns
    /// Opened parent descriptor and retained edges from the registered root.
    #[cfg(test)]
    pub(super) fn parent(&self, path: &str) -> Result<Parent, StorageError> {
        self.recheck()?;
        self.parent_within(path)
    }
    /// Retain the directory edges of a path from the held root descriptor, without a
    /// recheck of the registered root path.
    ///
    /// Every open is relative to the held descriptor, whose device and inode matched
    /// the registration when it opened, so the walk reaches the files of the
    /// registered directory whatever the root path names meanwhile. A caller that
    /// walks many paths checks the root path once before and once after them.
    /// # Errors
    /// Refuses invalid syscall names and parent traversal failures.
    /// # Arguments
    /// * `path` - Already validated relative file path whose final component is excluded.
    /// # Returns
    /// Opened parent descriptor and retained edges from the registered root.
    pub(super) fn parent_within(&self, path: &str) -> Result<Parent, StorageError> {
        let mut current = self.directory.try_clone().map_err(io)?;
        let mut edges = Vec::new();
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                break;
            }
            let child = name(part.as_bytes())?;
            let next = directory_at(&current, &child)?;
            let facts = Facts::read(&next)?;
            edges.push((current, child, facts));
            current = next;
        }
        Ok(Parent {
            directory: current,
            edges,
        })
    }
}
impl Parent {
    /// Build a parent from a directory and the edges that reached it.
    /// # Arguments
    /// * `directory` - The open directory that holds the leaf.
    /// * `edges` - Each parent descriptor, the name of its child and the facts of the child.
    /// # Returns
    /// The parent.
    pub(super) fn from_edges(directory: File, edges: Vec<(File, CString, Facts)>) -> Self {
        Self { directory, edges }
    }
    /// Give the device and inode of the directory that holds the leaf.
    /// # Arguments
    /// * `root` - The root that the path starts from.
    /// # Returns
    /// The identity of the last directory edge, or of the root for a leaf at the root.
    pub(super) fn identity(&self, root: &OpenedRoot) -> (u64, u64) {
        self.edges
            .last()
            .map(|(_, _, facts)| (facts.device, facts.inode))
            .unwrap_or_else(|| root.identity())
    }
    /// Give the identity of each directory below the root on the path, in order.
    /// # Returns
    /// The facts of each directory edge, with no descriptor.
    pub(super) fn identities(&self) -> Vec<Facts> {
        self.edges
            .iter()
            .map(|(_, _, facts)| facts.clone())
            .collect()
    }
    /// Compare the directories of this path with identities saved earlier.
    /// # Arguments
    /// * `saved` - The identities that [`Self::identities`] gave for the same path.
    /// # Returns
    /// Whether each directory is the same object, in the same order.
    pub(super) fn same_identities(&self, saved: &[Facts]) -> bool {
        self.edges.len() == saved.len()
            && self
                .edges
                .iter()
                .zip(saved)
                .all(|((_, _, facts), old)| facts.same_object(old))
    }
    /// Verify that the registered root and every retained parent edge still match.
    /// # Errors
    /// Refuses replaced directory edges and filesystem failures.
    /// # Arguments
    /// * `root` - Registered root whose identity and ancestry must still match.
    /// # Returns
    /// Success when the root and all retained parent edges remain reachable unchanged.
    #[cfg(test)]
    pub(super) fn recheck(&self, root: &OpenedRoot) -> Result<(), StorageError> {
        root.recheck()?;
        self.recheck_edges()
    }
    /// Verify that every retained parent edge still names the same directory, without
    /// a recheck of the registered root path.
    ///
    /// Each edge opens again from the retained descriptor of its parent, with no
    /// symlink followed, so the check needs no walk from `/`. A caller that captures
    /// many files checks the root path once before and once after them.
    /// # Errors
    /// Refuses replaced directory edges and filesystem failures.
    /// # Returns
    /// Success when all retained parent edges remain reachable unchanged.
    pub(super) fn recheck_edges(&self) -> Result<(), StorageError> {
        for (parent, name, facts) in &self.edges {
            let child = directory_at(parent, name)?;
            if !facts.same_object(&Facts::read(&child)?) {
                return Err(StorageError::state("checkout parent replaced"));
            }
        }
        Ok(())
    }
    /// Open an exactly spelled regular leaf without following a symlink, after the
    /// caller admits its facts.
    ///
    /// It reads the facts of the leaf with `fstatat` and `AT_SYMLINK_NOFOLLOW`, and
    /// refuses a leaf that is not a regular file. It then gives the facts to `admit`,
    /// which refuses a protected leaf. The call opens the leaf only when `admit`
    /// succeeds, so the command never opens the database or a sidecar. When a process
    /// closes any descriptor of a file, the system drops every POSIX lock that the
    /// process holds on that file, the locks of SQLite included (section 2.2 of
    /// <https://sqlite.org/howtocorrupt.html>).
    ///
    /// The leaf can change between the `fstatat` and the open. So the open descriptor
    /// must have the device and inode that `admit` saw. If it has others, the call
    /// refuses the leaf. The descriptor may be the database, so it stays open until
    /// the process exits.
    /// # Errors
    /// Refuses syscall failures, spelling mismatches, nonregular leaves, each refusal
    /// of `admit` and a leaf replaced before the open.
    /// # Arguments
    /// * `basename` - Exact NUL-terminated leaf name relative to this parent.
    /// * `admit` - Takes the facts of the leaf before the open, and refuses a leaf that
    ///   must not be opened.
    /// # Returns
    /// Owned descriptor for the exactly spelled regular file.
    pub(super) fn regular(
        &self,
        basename: &CStr,
        admit: impl FnOnce(&Facts) -> Result<(), StorageError>,
    ) -> Result<File, StorageError> {
        match self.regular_or_denied(basename, admit)? {
            Leaf::Open(file) => Ok(file),
            Leaf::Denied(_, error) => Err(io(error)),
        }
    }

    /// Open a regular leaf as [`Parent::regular`] does, but give its facts when the
    /// system denies the open, as for a file with no read permission.
    ///
    /// Fossil looks at such a file with `stat` alone, and goes on while it needs none of
    /// its bytes. So a caller that needs only the facts goes on too.
    /// # Arguments
    /// * `basename` - Exact NUL-terminated leaf name relative to this parent.
    /// * `admit` - Takes the facts of the leaf before the open, and refuses a leaf that
    ///   must not be opened.
    /// # Returns
    /// The open file, or the facts of the leaf and the error of the denied open.
    /// # Errors
    /// As for [`Parent::regular`], except the denied open.
    pub(super) fn regular_or_denied(
        &self,
        basename: &CStr,
        admit: impl FnOnce(&Facts) -> Result<(), StorageError>,
    ) -> Result<Leaf, StorageError> {
        let seen = Facts::from_stat(&entry_stat(&self.directory, basename).map_err(io)?);
        if u64::from(seen.mode) & u64::from(libc::S_IFMT) != u64::from(libc::S_IFREG) {
            return Err(StorageError::state("expected regular checkout leaf"));
        }
        admit(&seen)?;
        let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK;
        // SAFETY: borrowed descriptor and name remain live; openat requests only a
        // read-only existing leaf, never creation, and refuses final symbolic links.
        let fd = unsafe {
            libc::openat(
                self.directory.as_raw_fd(),
                basename.as_ptr(),
                flags,
                0o600 as libc::c_uint,
            )
        };
        if fd < 0 {
            let error = std::io::Error::last_os_error();
            return if error.kind() == std::io::ErrorKind::PermissionDenied {
                Ok(Leaf::Denied(seen, error))
            } else {
                Err(io(error))
            };
        }
        // SAFETY: This nonnegative openat result has no prior Rust owner; File takes ownership
        // once and closes it on every subsequent error path.
        let file = unsafe { File::from_raw_fd(fd) };
        // An open file of another identity, or one whose facts cannot be read, may be
        // the database, and a close could drop the locks of SQLite. So it stays open.
        if !Facts::read(&file).is_ok_and(|opened| opened.same_identity(&seen)) {
            std::mem::forget(file);
            return Err(StorageError::state("tracking leaf replaced"));
        }
        // The identity is that of the regular file that `fstatat` saw, so the open
        // file is regular too.
        exact_spelling(&file, basename)?;
        Ok(Leaf::Open(file))
    }
}

/// A regular leaf that [`Parent::regular_or_denied`] opened, or whose open the system
/// denied.
pub(super) enum Leaf {
    /// The open file.
    Open(File),
    /// The facts that `fstatat` gave, and the error of the denied open.
    Denied(Facts, std::io::Error),
}

/// Give the kind of the object that a name of an open directory reaches once a final
/// symlink is followed.
/// # Arguments
/// * `parent` - The open directory.
/// * `child` - The name of the entry.
/// # Returns
/// The kind, or `None` when the lookup fails, as for a symlink that leads nowhere.
pub(super) fn followed_kind(parent: &File, child: &CStr) -> Option<Kind> {
    let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: the descriptor and the name stay live through the call, and fstatat
    // writes one whole stat record into the buffer when it returns 0.
    let result = unsafe { libc::fstatat(parent.as_raw_fd(), child.as_ptr(), stat.as_mut_ptr(), 0) };
    // SAFETY: fstatat returned 0, so it wrote the whole record.
    (result == 0).then(|| Kind::of(unsafe { stat.assume_init() }.st_mode))
}
/// Read a finite regular file and compare descriptor facts before and after.
/// # Errors
/// Refuses exhausted bounds, allocation or I/O failures and changes during the read.
/// # Arguments
/// * `file` - Open regular-file descriptor read from its current offset.
/// * `path` - The tracked path of the file, for the refusal of a file that is too large.
/// * `ceiling` - Maximum allowed byte length for this file.
/// * `buffer` - Nonzero maximum size of each read buffer.
/// # Returns
/// Complete observed bytes and descriptor facts unchanged across the read.
pub(super) fn read(
    file: &mut File,
    path: &str,
    ceiling: u64,
    buffer: usize,
) -> Result<(Vec<u8>, Facts), StorageError> {
    read_inner(file, path, ceiling, buffer, None)
}

/// Charge complete file storage and read buffers before allocating either.
/// # Arguments
/// * `file` - Open regular descriptor at its initial offset.
/// * `path` - The tracked path of the file, for the refusal of a file that is too large.
/// * `ceiling` - Remaining retained file-byte allowance.
/// * `buffer` - Maximum temporary read-buffer size.
/// * `work` - Borrowed complete operation ledger.
/// # Returns
/// Complete bytes and stable descriptor facts.
/// # Errors
/// Refuses exhausted work, unstable descriptors, allocation and I/O errors.
pub(super) fn read_budget(
    file: &mut File,
    path: &str,
    ceiling: u64,
    buffer: usize,
    work: &mut crate::storage::content::Budget,
) -> Result<(Vec<u8>, Facts), StorageError> {
    read_inner(file, path, ceiling, buffer, Some(work))
}

/// Perform the shared bounded read after optionally reserving its work.
/// # Arguments
/// * `file` - Open regular descriptor.
/// * `path` - The tracked path of the file, for the refusal of a file that is too large.
/// * `ceiling` - Maximum retained file bytes.
/// * `buffer` - Nonzero read-buffer ceiling.
/// * `work` - Optional complete recording ledger.
/// # Returns
/// Complete observed bytes and stable facts.
/// # Errors
/// Refuses finite limits, unstable descriptors and I/O errors.
fn read_inner(
    file: &mut File,
    path: &str,
    ceiling: u64,
    buffer: usize,
    work: Option<&mut crate::storage::content::Budget>,
) -> Result<(Vec<u8>, Facts), StorageError> {
    let before = Facts::read(file)?;
    if before.size > ceiling {
        return Err(StorageError::state(format!(
            "the file {path:?} has {} bytes, more than the {ceiling} bytes that one file may have",
            before.size
        )));
    }
    // The caller refuses a zero buffer with its other tracking ceilings.
    let length = usize::try_from(before.size)
        .map_err(|_| StorageError::state("checkout read size overflow"))?;
    if let Some(work) = work {
        // Retained output, byte-copy work and the temporary read buffer share one ledger.
        let charge = length
            .checked_mul(2)
            .and_then(|total| total.checked_add(buffer.min(length.saturating_add(1)).max(1)))
            .ok_or_else(|| StorageError::state("recording read work overflow"))?;
        work.charge_decoded(charge)?;
    }
    let bytes = read_bounded(file, length, buffer)?;
    require_read_facts(&before, &Facts::read(file)?, bytes.len(), length)?;
    Ok((bytes, before))
}

/// Read no more than an already authenticated descriptor length.
/// # Arguments
/// * `file` - Reader from its current offset.
/// * `length` - Previously observed finite byte length.
/// * `buffer` - Nonzero bounded chunk ceiling, checked by the calling descriptor reader.
/// # Returns
/// Read bytes within the observed length.
/// # Errors
/// Refuses growth, allocation and I/O errors.
fn read_bounded(
    file: &mut impl Read,
    length: usize,
    buffer: usize,
) -> Result<Vec<u8>, StorageError> {
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(length)
        .map_err(|e| StorageError::caused("tracking read allocation", e))?;
    let mut chunk = vec![0; buffer.min(length.saturating_add(1)).max(1)];
    loop {
        let count = file.read(&mut chunk).map_err(io)?;
        if count == 0 {
            break;
        }
        if bytes.len().checked_add(count).is_none_or(|n| n > length) {
            return Err(StorageError::state("checkout leaf grew while reading"));
        }
        bytes.extend_from_slice(&chunk[..count]);
    }
    Ok(bytes)
}

/// Validate complete read length and final descriptor identity/metadata.
/// # Arguments
/// * `before` - Facts captured before reading.
/// * `after` - Facts observed after reading.
/// * `actual` - Number of bytes read.
/// * `expected` - Authenticated initial byte length.
/// # Returns
/// Success for a complete unchanged descriptor read.
/// # Errors
/// Refuses byte-length or descriptor-fact changes.
fn require_read_facts(
    before: &Facts,
    after: &Facts,
    actual: usize,
    expected: usize,
) -> Result<(), StorageError> {
    if actual != expected || before != after {
        return Err(StorageError::state("checkout leaf changed while reading"));
    }
    Ok(())
}
#[cfg(target_os = "macos")]
/// Compare the descriptor basename with the exact requested native bytes.
/// # Errors
/// Refuses pathname lookup failures and spelling or case mismatches.
/// # Arguments
/// * `file` - Live descriptor whose actual basename is inspected.
/// * `requested` - Exact expected native basename bytes.
/// # Returns
/// Success when the descriptor basename matches byte for byte.
pub(super) fn exact_spelling(file: &File, requested: &CStr) -> Result<(), StorageError> {
    let mut bytes = vec![0u8; libc::PATH_MAX as usize];
    // SAFETY: The File descriptor stays live and bytes is a writable PATH_MAX buffer,
    // as F_GETPATH requires; its initialized bytes are inspected only after success.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETPATH, bytes.as_mut_ptr()) } == -1 {
        return Err(io(std::io::Error::last_os_error()));
    }
    let end = bytes
        .iter()
        .position(|b| *b == 0)
        .ok_or_else(|| StorageError::state("descriptor pathname exceeds platform bound"))?;
    let actual = bytes[..end].rsplit(|b| *b == b'/').next().unwrap_or(&[]);
    if actual != requested.to_bytes() {
        return Err(StorageError::state("checkout path spelling/case mismatch"));
    }
    Ok(())
}
#[cfg(target_os = "linux")]
/// Compare the descriptor basename with the exact requested native bytes.
/// # Errors
/// Refuses pathname lookup failures and spelling or case mismatches.
/// # Arguments
/// * `file` - Live descriptor whose actual basename is inspected.
/// * `requested` - Exact expected native basename bytes.
/// # Returns
/// Success when the descriptor basename matches byte for byte.
pub(super) fn exact_spelling(file: &File, requested: &CStr) -> Result<(), StorageError> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())).map_err(io)?;
    let actual = path
        .file_name()
        .ok_or_else(|| StorageError::state("descriptor has no basename"))?;
    if actual.as_bytes() != requested.to_bytes() {
        return Err(StorageError::state("checkout path spelling/case mismatch"));
    }
    Ok(())
}

#[cfg(test)]
mod boundary_controls {
    //! Exercise root spelling, descriptor facts and exact basename checks.
    use super::*;
    use std::{io::Write, os::unix::fs::PermissionsExt};
    /// Refuse oversized or noncanonical roots and mismatched registered identities.
    /// # Panics
    /// Panics if fixture setup fails or an invalid root is accepted or misreported.
    #[test]
    fn root_spelling_bounds_and_identity_are_explicit() {
        assert_eq!(
            absolute(Path::new(&format!(
                "/{}",
                "x".repeat(libc::PATH_MAX as usize)
            )))
            .err()
            .unwrap()
            .operation,
            "registered root exceeds platform path ceiling"
        );
        assert_eq!(
            absolute(Path::new("relative")).err().unwrap().operation,
            "registered root must be absolute"
        );
        assert_eq!(
            absolute(Path::new("/..")).err().unwrap().operation,
            "registered root is not normalized"
        );
        let temp = tempfile::tempdir().unwrap();
        let path = std::fs::canonicalize(temp.path()).unwrap();
        let facts = std::fs::metadata(&path).unwrap();
        assert_eq!(
            OpenedRoot::open(&path, facts.dev(), facts.ino().checked_add(1).unwrap())
                .err()
                .unwrap()
                .operation,
            "registered root identity changed"
        );
    }
    /// Detect file growth, incomplete reads and metadata changes against retained facts.
    /// # Panics
    /// Panics if fixture setup fails or changed descriptor facts or bytes pass validation.
    #[test]
    fn captured_length_and_final_facts_refuse_real_changes() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("file");
        std::fs::write(&path, b"one").unwrap();
        let mut file = File::open(&path).unwrap();
        let before = Facts::read(&file).unwrap();
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"two")
            .unwrap();
        assert_eq!(
            read_bounded(&mut file, before.size as usize, 2)
                .unwrap_err()
                .operation,
            "checkout leaf grew while reading"
        );
        let after = Facts::read(&file).unwrap();
        assert_eq!(
            require_read_facts(&before, &after, 3, 3)
                .unwrap_err()
                .operation,
            "checkout leaf changed while reading"
        );
        assert_eq!(
            require_read_facts(&after, &after, 2, 6)
                .unwrap_err()
                .operation,
            "checkout leaf changed while reading"
        );
        assert!(require_read_facts(&after, &after, 6, 6).is_ok());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(require_read_facts(&after, &Facts::read(&file).unwrap(), 6, 6).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"onetwo");
    }
    /// A leaf with no read permission gives its facts and the denied open, and a caller
    /// that needs the open file gets the error of the open. Any other failure of the open
    /// is an error. Root opens every file, so the denied open is checked only for
    /// another user.
    /// # Panics
    /// Panics if the open passes or gives other facts.
    #[test]
    fn a_denied_open_keeps_the_facts_of_the_leaf() {
        use super::super::as_root;
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("shut");
        std::fs::write(&path, b"secret").unwrap();
        let parent = Parent::from_edges(File::open(temp.path()).unwrap(), Vec::new());
        // Any other failure of the open is an error: here the leaf goes after its stat.
        let error = parent
            .regular_or_denied(&name(b"shut").unwrap(), |_| {
                std::fs::rename(&path, temp.path().join("gone")).unwrap();
                Ok(())
            })
            .err()
            .unwrap();
        assert_eq!(error.operation, "checkout filesystem syscall failed");
        std::fs::rename(temp.path().join("gone"), &path).unwrap();
        let false = as_root() else { return };
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        let leaf = parent.regular_or_denied(&name(b"shut").unwrap(), |_| Ok(()));
        assert!(matches!(
            leaf,
            Ok(Leaf::Denied(facts, error))
                if facts.size == 6 && error.kind() == std::io::ErrorKind::PermissionDenied
        ));
        let error = parent
            .regular(&name(b"shut").unwrap(), |_| Ok(()))
            .err()
            .unwrap();
        assert_eq!(error.operation, "checkout filesystem syscall failed");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(matches!(
            parent.regular_or_denied(&name(b"shut").unwrap(), |_| Ok(())),
            Ok(Leaf::Open(_))
        ));
    }
    /// Refuse a requested basename that differs from the descriptor's actual spelling.
    /// # Panics
    /// Panics if fixture setup fails or a spelling mismatch is accepted or misreported.
    #[test]
    fn exact_descriptor_basename_refuses_different_spelling() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("Actual");
        std::fs::write(&path, b"working").unwrap();
        let file = File::open(&path).unwrap();
        assert_eq!(
            exact_spelling(&file, &name(b"actual").unwrap())
                .unwrap_err()
                .operation,
            "checkout path spelling/case mismatch"
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"working");
    }
    #[cfg(target_os = "macos")]
    /// Preserve a pathname-query failure for a descriptor without a filesystem name.
    /// # Panics
    /// Panics if socket creation fails or the unnamed descriptor passes the spelling check.
    #[test]
    fn descriptor_path_query_refuses_a_real_socket() {
        let (socket, _peer) = std::os::unix::net::UnixStream::pair().unwrap();
        let descriptor: std::os::fd::OwnedFd = socket.into();
        let file = File::from(descriptor);
        assert!(exact_spelling(&file, &name(b"socket").unwrap()).is_err());
    }
}
