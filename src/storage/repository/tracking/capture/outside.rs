//! Read a file or a folder outside the working copy, for `gos v capture`.
//!
//! The caller names `PATH`, one file or one folder anywhere on disk outside the working
//! copy. A folder is read in full, with every regular file below it, and no symbolic
//! link is followed. A symbolic link, a FIFO, a socket or a device below `PATH` is
//! skipped and listed. Each directory and file opens relative to the descriptor of its
//! folder, with no symbolic link followed, so a rename during the read cannot send the
//! read to another object.
//!
//! The walk refuses, before anything is stored:
//! - `PATH` that is a symbolic link, or is not a file or a folder;
//! - a part of `PATH`, or an entry below it, named `.gossil` in any letter case, and a
//!   folder below it that holds another Fossil checkout;
//! - `PATH` that is a working copy of the repository, lies in one, or holds one, by its
//!   path and by the device and inode of each folder. The device and inode that the
//!   registration stores count while the root still has them, or for a folder that holds
//!   `.gossil`, as a moved working copy does (see [`Fence::add_root`]);
//! - the SQLite file and its sidecars, by device and inode;
//! - a Fossil repository by its header, such as a backup of the SQLite file, and a
//!   `-wal`, `-shm` or `-journal` beside one;
//! - a name that is not UTF-8 or that a check-in cannot hold, and the path ceilings.
//!
//! [`Source::read`] reads the size of a file first, then exactly that many bytes, so a
//! file that grows during the read gives a prefix. A file that is shorter than its size
//! at the start of the read is refused by name.
//!
//! ## Recommendations
//! Keep each rule of which files a capture records here, so that the capture and its
//! tests read one list.
use super::super::TrackingLimits;
use super::StorageError;
use super::unix::{self, Kind};
use std::{
    ffi::CString,
    fs::File,
    io::Read,
    os::fd::{AsRawFd, FromRawFd},
    path::{Component, Path, PathBuf},
};

/// The application ID that Fossil writes at byte 68 of the header of each repository.
const FOSSIL_APPLICATION_ID: u32 = 252_006_673;

/// The first bytes of a SQLite database file.
const SQLITE_HEADER: &[u8; 16] = b"SQLite format 3\0";

/// The sidecars that SQLite keeps beside a database.
const SIDECARS: [&str; 3] = ["-wal", "-shm", "-journal"];

/// What a capture must not read: the working copies of the repository and its own files.
pub(in crate::storage::repository) struct Fence {
    /// The registered root of each working copy of the repository.
    pub(in crate::storage::repository) roots: Vec<PathBuf>,
    /// The device and inode of each registered root whose path still has them, or whose
    /// path cannot be read. Each folder with such an identity is a working copy.
    pub(in crate::storage::repository) root_identities: Vec<(u64, u64)>,
    /// The stored device and inode of each registered root whose path is missing or has
    /// another identity. The working copy was moved or deleted. The file system may give
    /// a deleted inode to a new folder, so such an identity counts only for a folder that
    /// holds an entry `.gossil`, as a moved working copy does.
    pub(in crate::storage::repository) moved_identities: Vec<(u64, u64)>,
    /// The device and inode of the SQLite file and of each sidecar that exists.
    pub(in crate::storage::repository) protected: Vec<(u64, u64)>,
}

impl Fence {
    /// Add the registered root of one working copy, with its stored device and inode.
    ///
    /// The identity goes to `root_identities` when the root path still has it. It also goes
    /// there when the root cannot be read for a cause other than a missing path, so that
    /// capture refuses when it cannot tell.
    /// It goes to `moved_identities` when the path is missing or has another identity.
    /// # Arguments
    /// * `root` - The registered root.
    /// * `identity` - The device and inode that the registration stores.
    pub(in crate::storage::repository) fn add_root(&mut self, root: PathBuf, identity: (u64, u64)) {
        use std::os::unix::fs::MetadataExt;
        let here = match std::fs::metadata(&root) {
            Ok(meta) => (meta.dev(), meta.ino()) == identity,
            Err(error) => !missing(&error),
        };
        if here {
            self.root_identities.push(identity);
        } else {
            self.moved_identities.push(identity);
        }
        // A folder above the root that became a symbolic link gives the root a second
        // spelling, which the canonical PATH may use.
        self.roots.extend(
            std::fs::canonicalize(&root)
                .ok()
                .filter(|real| *real != root),
        );
        self.roots.push(root);
    }

    /// Say whether a folder with a device and inode is a working copy of the repository.
    /// # Arguments
    /// * `identity` - The device and inode of the folder.
    /// * `holds_gossil` - Says whether the folder holds an entry `.gossil`. It runs only
    ///   for the stored identity of a moved root.
    /// # Returns
    /// True for the identity of a root that is still there, and for the stored identity
    /// of a moved root in a folder that holds `.gossil`.
    fn is_working_copy(&self, identity: (u64, u64), holds_gossil: impl FnOnce() -> bool) -> bool {
        self.root_identities.contains(&identity)
            || (self.moved_identities.contains(&identity) && holds_gossil())
    }
}

/// Say whether an error of a lookup means that nothing is at the path.
/// # Arguments
/// * `error` - The error.
/// # Returns
/// True for `ENOENT`, and for `ENOTDIR` when a folder of the path is now a file.
fn missing(error: &std::io::Error) -> bool {
    matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR))
}

/// Say whether a folder holds an entry `.gossil`, of any kind. A lookup that fails for a
/// cause other than a missing entry counts as one, so that capture refuses when it cannot
/// tell.
/// # Arguments
/// * `folder` - The path of the folder.
/// # Returns
/// True when the entry is there or cannot be ruled out.
fn holds_gossil(folder: &Path) -> bool {
    match std::fs::symlink_metadata(folder.join(".gossil")) {
        Ok(_) => true,
        Err(error) => !missing(&error),
    }
}

/// One regular file that a capture reads.
#[derive(Clone, Debug)]
pub(in crate::storage::repository) struct SourceFile {
    /// The path below `PATH`, or the name of the file when `PATH` is a file.
    pub(in crate::storage::repository) rel: String,
    /// The names of the folders from the descriptor of the source, then of the file.
    parts: Vec<CString>,
    /// The device and inode that the walk saw.
    identity: (u64, u64),
}

/// One entry below `PATH` that a capture skips, because it follows no symbolic link and
/// reads only regular files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedEntry {
    /// The path below `PATH`.
    pub rel: String,
    /// What the entry is: `symbolic link` or `special file`.
    pub kind: &'static str,
}

/// The files of `PATH`, ready to read one at a time.
pub(in crate::storage::repository) struct Source {
    /// The folder `PATH`, or the folder that holds the file `PATH`.
    base: File,
    /// Each regular file, in byte order of its path.
    pub(in crate::storage::repository) files: Vec<SourceFile>,
    /// Each entry that the walk skipped, in byte order of its path.
    pub(in crate::storage::repository) skipped: Vec<SkippedEntry>,
}

/// The words of a refusal of a capture.
/// # Arguments
/// * `text` - What is refused and why.
/// # Returns
/// The refusal, which says that nothing was recorded.
fn refused(text: impl std::fmt::Display) -> StorageError {
    StorageError::state(format!("capture refuses: {text}; nothing was recorded"))
}

/// Give the refusal of a failed system call on a path, as a function of its error.
/// # Arguments
/// * `what` - What failed, with the path, such as `cannot read PATH`.
/// # Returns
/// The function that names the error.
fn cannot<E: std::fmt::Display>(what: String) -> impl FnOnce(E) -> StorageError {
    move |error| refused(format!("{what}: {error}"))
}

/// Say whether a name is `.gossil` in any letter case.
/// # Arguments
/// * `name` - The bytes of a name.
/// # Returns
/// True for such a name.
fn gossil(name: &[u8]) -> bool {
    name.eq_ignore_ascii_case(b".gossil")
}

/// Say whether bytes begin with the header of a Fossil repository.
/// # Arguments
/// * `head` - The first bytes of a file.
/// # Returns
/// True when the bytes are a SQLite header with the application ID of Fossil.
fn fossil_header(head: &[u8]) -> bool {
    head.len() >= 72
        && head.starts_with(SQLITE_HEADER)
        && u32::from_be_bytes([head[68], head[69], head[70], head[71]]) == FOSSIL_APPLICATION_ID
}

/// Resolve `PATH` to an absolute path: its folders with their symbolic links resolved,
/// and its last part as written.
/// # Arguments
/// * `path` - `PATH` as given, absolute or relative to the current folder.
/// # Returns
/// The folder that holds `PATH`, and the last part of `PATH`, or `None` when `PATH` ends
/// in `.`, `..` or `/` and so names a folder whole.
/// # Errors
/// Refuses a path whose folder is missing or cannot be read.
fn resolve(path: &Path) -> Result<(PathBuf, Option<std::ffi::OsString>), StorageError> {
    let shown = path.display();
    let missing = || cannot(format!("cannot read {shown}"));
    if path.as_os_str().is_empty() {
        return Err(refused("--from names no path"));
    }
    // `components` drops a trailing `/`, so `LINK/` is refused as a link too.
    match path.components().next_back() {
        Some(Component::Normal(name)) => {
            let parent = match path.parent() {
                Some(parent) if !parent.as_os_str().is_empty() => parent.to_owned(),
                _ => PathBuf::from("."),
            };
            Ok((
                std::fs::canonicalize(parent).map_err(missing())?,
                Some(name.to_owned()),
            ))
        }
        _ => Ok((std::fs::canonicalize(path).map_err(missing())?, None)),
    }
}

/// The name of the database that a sidecar name such as `REPO-wal` serves.
/// # Arguments
/// * `name` - The name of a file.
/// # Returns
/// The name without its sidecar tail, or `None`.
fn sidecar_base(name: &[u8]) -> Option<&[u8]> {
    SIDECARS
        .iter()
        .find_map(|tail| name.strip_suffix(tail.as_bytes()))
}

/// Refuse a sidecar of a Fossil repository that lies beside it, because it holds the
/// pages of that repository.
/// # Arguments
/// * `directory` - The open folder of the file.
/// * `name` - The name of the file.
/// * `shown` - Its path, for the refusal.
/// # Returns
/// Success for each other file.
/// # Errors
/// Names the sidecar.
fn refuse_sidecar(directory: &File, name: &[u8], shown: &str) -> Result<(), StorageError> {
    if sidecar_base(name).is_some_and(|base| sibling_is_fossil(directory, base)) {
        return Err(refused(format!(
            "{shown} is a sidecar of the Fossil repository beside it"
        )));
    }
    Ok(())
}

/// Refuse a file whose name Fossil reserves for a checkout, such as `_FOSSIL_` or
/// `.fslckout-wal`. Fossil's `manifest_parse` drops the F card of such a name, so a
/// check-in that held it would not be canonical.
/// # Arguments
/// * `name` - The name of the file.
/// * `shown` - Its path, for the refusal.
/// # Returns
/// Success for a name that a check-in can hold.
/// # Errors
/// Names the file.
fn refuse_reserved(name: &[u8], shown: &str) -> Result<(), StorageError> {
    if super::fossil_reserved(name, false) {
        return Err(refused(format!(
            "{shown} has a name that Fossil keeps for the database of a checkout, and no check-in can hold it"
        )));
    }
    Ok(())
}

/// Say why a capture or an export may not read or write a path.
///
/// The path is refused when its spelling shows that it is, lies in or holds a working
/// copy of the repository, or when it has a part named `.gossil` in any letter case. It
/// is also refused when the path, or a folder of it, has the device and inode of the
/// root of a working copy, by the rule of [`Fence::is_working_copy`]. So a second name of
/// a working copy, such as a bind mount, a symbolic link of a folder above or a moved
/// folder, is caught too. The function is the one rule of both commands.
/// # Arguments
/// * `full` - The absolute path, with its folders resolved.
/// * `fence` - The working copies.
/// # Returns
/// The reason, or `None` for a path outside every working copy.
pub(in crate::storage::repository) fn inside_working_copy(
    full: &Path,
    fence: &Fence,
) -> Option<String> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    let shown = full.display();
    if full
        .components()
        .any(|part| matches!(part, Component::Normal(name) if gossil(name.as_bytes())))
    {
        return Some(format!(
            "{shown} lies in a folder .gossil, which holds the locator of a working copy"
        ));
    }
    for root in &fence.roots {
        if full == root || full.starts_with(root) {
            return Some(format!(
                "{shown} lies in the working copy {}; gos v commit records the working files of a compartment, so give a path outside each working copy",
                root.display()
            ));
        }
        if root.starts_with(full) {
            return Some(format!(
                "{shown} holds the working copy {}; give a path outside each working copy",
                root.display()
            ));
        }
    }
    for folder in full.ancestors() {
        if let Ok(meta) = std::fs::metadata(folder)
            && fence.is_working_copy((meta.dev(), meta.ino()), || holds_gossil(folder))
        {
            return Some(format!(
                "{} is a working copy of this repository, and {shown} lies in it or is it",
                folder.display()
            ));
        }
    }
    None
}

/// Open a path as a directory for lookups, with its symbolic links followed.
/// # Arguments
/// * `path` - The absolute path.
/// # Returns
/// The descriptor.
/// # Errors
/// Refuses a path that cannot be opened.
fn open_folder(path: &Path) -> Result<File, StorageError> {
    unix::search_directory(path)
        .map_err(cannot(format!("cannot open the folder {}", path.display())))
}

impl Source {
    /// Walk `PATH` and list the files that a capture reads, and the entries that it
    /// skips, each list in byte order of the paths in it.
    /// # Arguments
    /// * `path` - `PATH` as given, absolute or relative to the current folder.
    /// * `fence` - The working copies and the files of the repository.
    /// * `limits` - The path ceilings, which count each file.
    /// * `charge` - Takes the bytes of each name, and refuses the walk when the work
    ///   allowance runs out.
    /// # Returns
    /// The source.
    /// # Errors
    /// The refusals of the module documentation, and failed system calls, each of which
    /// names the path.
    pub(in crate::storage::repository) fn open(
        path: &Path,
        fence: &Fence,
        limits: TrackingLimits,
        charge: &mut dyn FnMut(usize) -> Result<(), StorageError>,
    ) -> Result<Self, StorageError> {
        use std::os::unix::ffi::OsStrExt;
        let (folder, last) = resolve(path)?;
        let full = match &last {
            Some(name) => folder.join(name),
            None => folder.clone(),
        };
        if let Some(reason) = inside_working_copy(&full, fence) {
            return Err(refused(reason));
        }
        let shown = full.display().to_string();
        let mut source = match &last {
            Some(name) => {
                let parent = open_folder(&folder)?;
                let child = unix::name(name.as_bytes())?;
                let stat = unix::entry_stat(&parent, &child)
                    .map_err(cannot(format!("cannot read {shown}")))?;
                match Kind::of(stat.st_mode) {
                    Kind::Symlink => {
                        return Err(refused(format!(
                            "{shown} is a symbolic link, and capture follows none; give the path that it names"
                        )));
                    }
                    Kind::Other => {
                        return Err(refused(format!(
                            "{shown} is neither a regular file nor a folder"
                        )));
                    }
                    Kind::File => {
                        refuse_reserved(name.as_bytes(), &shown)?;
                        refuse_sidecar(&parent, name.as_bytes(), &shown)?;
                        let rel = utf8(name.as_bytes(), &shown)?;
                        #[allow(clippy::unnecessary_cast, reason = "the types differ by platform")]
                        let identity = (stat.st_dev as u64, stat.st_ino as u64);
                        let file = SourceFile {
                            rel,
                            parts: vec![child],
                            identity,
                        };
                        let mut source = Self {
                            base: parent,
                            files: Vec::new(),
                            skipped: Vec::new(),
                        };
                        source.admit_file(file, &folder, fence)?;
                        return Ok(source);
                    }
                    Kind::Directory => {
                        let base = unix::open_directory(&parent, &child)
                            .map_err(cannot(format!("cannot open the folder {shown}")))?;
                        Self {
                            base,
                            files: Vec::new(),
                            skipped: Vec::new(),
                        }
                    }
                }
            }
            None => {
                // A path that ends in `..`, `.` or `/` names a folder once resolved.
                let base =
                    File::open(&full).map_err(cannot(format!("cannot open the folder {shown}")))?;
                Self {
                    base,
                    files: Vec::new(),
                    skipped: Vec::new(),
                }
            }
        };
        let base = source.base.try_clone().map_err(unix::io)?;
        source.walk(&base, &full, &mut Vec::new(), fence, limits, charge)?;
        // The order of a folder differs by filesystem, so each list takes the byte order of
        // its paths, and the output and the manifest follow it.
        source
            .files
            .sort_by(|a, b| a.rel.as_bytes().cmp(b.rel.as_bytes()));
        source
            .skipped
            .sort_by(|a, b| a.rel.as_bytes().cmp(b.rel.as_bytes()));
        Ok(source)
    }

    /// Admit one regular file: refuse the SQLite file and its sidecars by identity, and
    /// keep the file.
    /// # Arguments
    /// * `file` - The file.
    /// * `folder` - The path of its folder, for the refusal.
    /// * `fence` - The files of the repository.
    /// # Returns
    /// Success after the file is kept.
    /// # Errors
    /// Names a file of the repository.
    fn admit_file(
        &mut self,
        file: SourceFile,
        folder: &Path,
        fence: &Fence,
    ) -> Result<(), StorageError> {
        if fence.protected.contains(&file.identity) {
            let name = file
                .parts
                .last()
                .map(|part| String::from_utf8_lossy(part.as_bytes()).into_owned())
                .unwrap_or_default();
            return Err(refused(format!(
                "{} is the SQLite file of this repository, or a sidecar of it",
                folder.join(name).display()
            )));
        }
        self.files.push(file);
        Ok(())
    }

    /// Walk one folder below `PATH`, and list its regular files and the entries that the
    /// capture skips. It takes the entries of the folder in byte order of their names, so
    /// the first refusal and the ceiling of the files fall on the same entry on every
    /// filesystem.
    /// # Arguments
    /// * `directory` - The open folder.
    /// * `path` - Its absolute path, for the refusals.
    /// * `parts` - The names from the base to the folder.
    /// * `fence` - The working copies and the files of the repository.
    /// * `limits` - The path ceilings.
    /// * `charge` - Takes the bytes of each name.
    /// # Returns
    /// Success after every entry below the folder.
    /// # Errors
    /// The refusals of [`Source::open`].
    fn walk(
        &mut self,
        directory: &File,
        path: &Path,
        parts: &mut Vec<CString>,
        fence: &Fence,
        limits: TrackingLimits,
        charge: &mut dyn FnMut(usize) -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        use std::os::unix::ffi::OsStrExt;
        let shown = path.display();
        if parts.len() >= limits.components {
            return Err(refused(format!(
                "{shown} lies more than {} folders deep",
                limits.components
            )));
        }
        let facts = unix::Facts::read(directory)?;
        if fence.is_working_copy((facts.device, facts.inode), || {
            unix::name(b".gossil")
                .and_then(|child| unix::entry_stat_if_present(directory, &child))
                .map_or(true, |stat| stat.is_some())
        }) {
            return Err(refused(format!(
                "{shown} is a working copy of this repository"
            )));
        }
        if unix::top_of_checkout(directory)? {
            return Err(refused(format!(
                "{shown} holds a working copy of a repository, a folder .gossil or a Fossil checkout"
            )));
        }
        let mut entries = unix::entries(directory, |name| charge(name.len()))
            .map_err(cannot(format!("cannot read the folder {shown}")))?;
        // In byte order of the names, so the first refusal and the ceiling of the files fall
        // on the same entry on every filesystem.
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        for entry in &entries {
            let full = path.join(std::ffi::OsStr::from_bytes(&entry.name));
            let full_shown = full.display().to_string();
            if gossil(&entry.name) {
                return Err(refused(format!(
                    "{full_shown} is a folder .gossil, which holds the locator of a working copy"
                )));
            }
            let name = utf8(&entry.name, &full_shown)?;
            let rel = parts
                .iter()
                .map(|part| String::from_utf8_lossy(part.as_bytes()).into_owned())
                .chain(std::iter::once(name))
                .collect::<Vec<_>>()
                .join("/");
            match entry.kind {
                Kind::Directory => {
                    let child = unix::name(&entry.name)?;
                    let opened = unix::open_directory(directory, &child)
                        .map_err(cannot(format!("cannot open the folder {full_shown}")))?;
                    parts.push(child);
                    self.walk(&opened, &full, parts, fence, limits, charge)?;
                    parts.pop();
                }
                Kind::File => {
                    if self.files.len() >= limits.paths {
                        return Err(refused(format!(
                            "{} holds more than the {} files that one capture may record",
                            path.display(),
                            limits.paths
                        )));
                    }
                    refuse_reserved(&entry.name, &full_shown)?;
                    refuse_sidecar(directory, &entry.name, &full_shown)?;
                    let mut file_parts = parts.clone();
                    file_parts.push(unix::name(&entry.name)?);
                    self.admit_file(
                        SourceFile {
                            rel,
                            parts: file_parts,
                            identity: (entry.device, entry.inode),
                        },
                        path,
                        fence,
                    )?;
                }
                Kind::Symlink => self.skipped.push(SkippedEntry {
                    rel,
                    kind: "symbolic link",
                }),
                Kind::Other => self.skipped.push(SkippedEntry {
                    rel,
                    kind: "special file",
                }),
            }
        }
        Ok(())
    }

    /// Read one file of the source: the size first, then exactly that many bytes.
    /// # Arguments
    /// * `file` - The file.
    /// * `largest` - The largest file, in bytes, that one capture may record.
    /// # Returns
    /// The bytes, and 1 when the owner may run the file, else 0.
    /// # Errors
    /// Refuses a file that changed into another object since the walk, a file over
    /// `largest`, a file shorter than its size at the start of the read, a Fossil
    /// repository by its header, and failed system calls, each by its path.
    pub(in crate::storage::repository) fn read(
        &self,
        file: &SourceFile,
        largest: u64,
    ) -> Result<(Vec<u8>, i64), StorageError> {
        let rel = file.rel.as_str();
        let failed = |error: std::io::Error| refused(format!("cannot read {rel}: {error}"));
        let (last, folders) = file
            .parts
            .split_last()
            .ok_or(StorageError::state("capture file has no name"))?;
        let mut directory = self.base.try_clone().map_err(unix::io)?;
        for part in folders {
            directory = unix::open_directory(&directory, part).map_err(failed)?;
        }
        // SAFETY: the descriptor and the name stay live through the call; O_NOFOLLOW
        // refuses a symbolic link, and O_NONBLOCK keeps a FIFO that took the place of
        // the file from blocking the open.
        let fd = unsafe {
            libc::openat(
                directory.as_raw_fd(),
                last.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(failed(std::io::Error::last_os_error()));
        }
        // SAFETY: openat returned a new descriptor that nothing else owns.
        let opened = unsafe { File::from_raw_fd(fd) };
        let facts = unix::Facts::read(&opened)?;
        if Kind::of(facts.mode as libc::mode_t) != Kind::File
            || (facts.device, facts.inode) != file.identity
        {
            return Err(refused(format!(
                "{rel} changed into another object during the capture; capture again"
            )));
        }
        if facts.size > largest {
            return Err(refused(format!(
                "{rel} has {} bytes, more than the {largest} bytes of one file that a capture may record",
                facts.size
            )));
        }
        // The size is under the ceiling, which fits usize.
        let size = usize::try_from(facts.size).unwrap_or(usize::MAX);
        let mut bytes = Vec::new();
        // A file that does not fit in memory is refused, and does not stop the process.
        let full = refused(format!("{rel} does not fit in memory"));
        bytes.try_reserve_exact(size).or(Err(full))?;
        (&opened)
            .take(facts.size)
            .read_to_end(&mut bytes)
            .map_err(failed)?;
        if bytes.len() < size {
            return Err(refused(format!(
                "{rel} had {size} bytes when the read began and fewer when it ended; capture again"
            )));
        }
        if fossil_header(&bytes) {
            return Err(refused(format!(
                "{rel} is a Fossil repository, such as a backup of the SQLite file, which holds every private artifact of it"
            )));
        }
        Ok((bytes, i64::from(facts.mode & 0o100 != 0)))
    }
}

/// Say whether an entry of a folder is a Fossil repository, by its first 72 bytes.
/// # Arguments
/// * `directory` - The open folder.
/// * `name` - The name of the entry.
/// # Returns
/// True for a regular file with the header of a Fossil repository. A file that cannot
/// be read counts as none.
fn sibling_is_fossil(directory: &File, name: &[u8]) -> bool {
    let opened = unix::name(name).ok().and_then(|child| {
        // SAFETY: the descriptor and the name stay live through the call, which follows
        // no symbolic link and does not block on a FIFO.
        let fd = unsafe {
            libc::openat(
                directory.as_raw_fd(),
                child.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
            )
        };
        // SAFETY: openat returned a new descriptor that nothing else owns.
        (fd >= 0).then(|| unsafe { File::from_raw_fd(fd) })
    });
    let mut head = Vec::with_capacity(72);
    opened.is_some_and(|opened| {
        opened.metadata().is_ok_and(|meta| meta.is_file())
            && (&opened).take(72).read_to_end(&mut head).is_ok()
            && fossil_header(&head)
    })
}

/// Give a name as UTF-8, which a check-in needs.
/// # Arguments
/// * `name` - The bytes of the name.
/// * `shown` - The path, for the refusal.
/// # Returns
/// The name.
/// # Errors
/// Refuses a name that is not UTF-8.
fn utf8(name: &[u8], shown: &str) -> Result<String, StorageError> {
    String::from_utf8(name.to_vec()).map_err(|_| {
        refused(format!(
            "the name of {shown} is not UTF-8, which a check-in needs"
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// PATH splits into its resolved folder and its last name, unless it names a folder
    /// whole, and an empty PATH is refused.
    #[test]
    fn a_path_resolves_to_a_folder_and_a_name() {
        let here = std::env::current_dir().unwrap().canonicalize().unwrap();
        assert_eq!(
            resolve(Path::new("Cargo.toml")).unwrap(),
            (here.clone(), Some("Cargo.toml".into()))
        );
        assert_eq!(resolve(Path::new("/")).unwrap(), (PathBuf::from("/"), None));
        assert_eq!(resolve(Path::new("src/..")).unwrap(), (here, None));
        let error = resolve(Path::new("")).unwrap_err();
        assert!(
            error.operation.contains("--from names no path"),
            "{}",
            error.operation
        );
    }

    /// The ceilings of the tests.
    fn limits() -> TrackingLimits {
        TrackingLimits {
            paths: 16,
            path_bytes: 4096,
            components: 8,
            retained_bytes: 1 << 20,
            io_buffer_bytes: 4096,
        }
    }

    /// A fence with no working copy and no file of a repository.
    fn open_fence() -> Fence {
        Fence {
            roots: Vec::new(),
            root_identities: Vec::new(),
            moved_identities: Vec::new(),
            protected: Vec::new(),
        }
    }

    /// Walk a path with the test ceilings.
    fn walk(path: &Path, fence: &Fence) -> Result<Source, StorageError> {
        Source::open(path, fence, limits(), &mut |_| Ok(()))
    }

    /// Give 40 names, `n00` to `n39`, in an order that is neither sorted nor sorted in
    /// reverse. A folder made in that order then lists them out of order, whether it lists
    /// its entries in the order of creation, in its reverse or, almost surely, by a hash of
    /// the name.
    fn shuffled_names() -> Vec<String> {
        (0..40)
            .map(|i| format!("n{:02}", (i * 17 + 5) % 40))
            .collect()
    }

    /// The skipped entries come in byte order of their paths, whatever the order of the
    /// folder. `a.b` comes before `a/l`, because `.` sorts before `/`, though the walk
    /// takes the folder `a` before the name `a.b`.
    #[test]
    fn the_skipped_entries_come_in_path_order() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("tool");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("a.txt"), b"a").unwrap();
        std::fs::create_dir(root.join("a")).unwrap();
        std::os::unix::fs::symlink("../a.txt", root.join("a/l")).unwrap();
        std::os::unix::fs::symlink("a.txt", root.join("a.b")).unwrap();
        for name in shuffled_names() {
            std::os::unix::fs::symlink("a.txt", root.join(&name)).unwrap();
            std::os::unix::fs::symlink("../a.txt", root.join("sub").join(&name)).unwrap();
        }
        let source = walk(&root, &open_fence()).unwrap();
        let rels: Vec<&str> = source
            .skipped
            .iter()
            .map(|entry| entry.rel.as_str())
            .collect();
        let mut sorted = rels.clone();
        sorted.sort_unstable();
        assert_eq!(rels.len(), 82);
        assert_eq!(rels, sorted);
        assert_eq!(rels[..2], ["a.b", "a/l"]);
    }

    /// The walk takes the entries of each folder in byte order of their names, so the
    /// first refusal names the same entry on every filesystem.
    #[test]
    fn the_first_refusal_follows_the_order_of_the_names() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("tool");
        for name in shuffled_names() {
            std::fs::create_dir_all(root.join(&name).join(".gossil")).unwrap();
        }
        let error = walk(&root, &open_fence()).err().unwrap().to_string();
        let named = |name: &str| {
            let path = root.join(name).display().to_string();
            error.contains(&format!("{path} ")) || error.contains(&format!("{path}/"))
        };
        assert!(named("n00"), "{error}");
        for other in shuffled_names().iter().filter(|name| *name != "n00") {
            assert!(!named(other), "{error}");
        }
    }

    /// A folder gives each regular file below it in path order, skips each symbolic link
    /// and FIFO, and reads each file whole with its mode.
    #[test]
    fn a_folder_gives_its_regular_files_and_skips_links_and_fifos() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("tool");
        std::fs::create_dir_all(root.join("b/c")).unwrap();
        std::fs::write(root.join("a.jsonl"), b"one\n").unwrap();
        std::fs::write(root.join("b/c/d.txt"), b"two").unwrap();
        std::fs::write(root.join("run.sh"), b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(root.join("run.sh"), std::fs::Permissions::from_mode(0o755))
            .unwrap();
        std::os::unix::fs::symlink(root.join("a.jsonl"), root.join("link")).unwrap();
        let fifo = unix::name(root.join("pipe").as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: the name is a live NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        let source = walk(&root, &open_fence()).unwrap();
        let rels: Vec<&str> = source.files.iter().map(|file| file.rel.as_str()).collect();
        assert_eq!(rels, ["a.jsonl", "b/c/d.txt", "run.sh"]);
        assert_eq!(
            source.skipped,
            [
                SkippedEntry {
                    rel: "link".into(),
                    kind: "symbolic link"
                },
                SkippedEntry {
                    rel: "pipe".into(),
                    kind: "special file"
                },
            ]
        );
        assert_eq!(
            source.read(&source.files[0], 100).unwrap(),
            (b"one\n".to_vec(), 0)
        );
        assert_eq!(source.read(&source.files[2], 100).unwrap().1, 1);
        let error = source.read(&source.files[0], 3).unwrap_err().to_string();
        assert!(
            error.contains("a.jsonl has 4 bytes, more than the 3 bytes"),
            "{error}"
        );
    }

    /// A file as PATH gives that file by its name. A symbolic link as PATH, a missing
    /// path and a FIFO are refused.
    #[test]
    fn a_file_is_taken_by_name_and_a_link_or_a_missing_path_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("session.jsonl");
        std::fs::write(&file, b"x").unwrap();
        let source = walk(&file, &open_fence()).unwrap();
        assert_eq!(source.files[0].rel, "session.jsonl");
        assert_eq!(source.read(&source.files[0], 10).unwrap().0, b"x");
        std::os::unix::fs::symlink(&file, dir.path().join("l")).unwrap();
        for (path, words) in [
            (dir.path().join("l"), "is a symbolic link"),
            (dir.path().join("none"), "cannot read"),
            (dir.path().join("none/x"), "cannot read"),
        ] {
            let error = walk(&path, &open_fence()).err().unwrap().to_string();
            assert!(error.contains(words), "{error}");
            assert!(error.ends_with("nothing was recorded"), "{error}");
        }
    }

    /// A file that changed into another object since the walk, or that is shorter than
    /// its size, is refused, and a file that grows gives the bytes of its first size.
    #[test]
    fn a_replaced_file_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("t");
        std::fs::write(&file, b"abc").unwrap();
        let source = walk(&file, &open_fence()).unwrap();
        // Keep the old inode alive, so that the new file cannot reuse it.
        std::fs::rename(&file, dir.path().join("kept")).unwrap();
        std::fs::write(dir.path().join("u"), b"zzzz").unwrap();
        std::fs::rename(dir.path().join("u"), &file).unwrap();
        let error = source.read(&source.files[0], 10).unwrap_err().to_string();
        assert!(error.contains("changed into another object"), "{error}");
    }

    /// `.gossil` in PATH or below it, a working copy by path or identity, the SQLite
    /// file by identity, a Fossil repository by header and a sidecar beside one are
    /// refused.
    #[test]
    fn the_fence_refuses_working_copies_and_repositories() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::create_dir_all(base.join("x/.GOSSIL")).unwrap();
        let error = walk(&base.join("x"), &open_fence())
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains("folder .gossil"), "{error}");
        let error = walk(&base.join("x/.GOSSIL"), &open_fence())
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains("lies in a folder .gossil"), "{error}");
        std::fs::create_dir_all(base.join("w/sub")).unwrap();
        let meta = std::fs::metadata(base.join("w")).unwrap();
        let fence = Fence {
            roots: vec![base.join("w")],
            root_identities: vec![(meta.dev(), meta.ino())],
            moved_identities: Vec::new(),
            protected: Vec::new(),
        };
        for (path, words) in [
            (base.join("w/sub"), "lies in the working copy"),
            (base.clone(), "holds the working copy"),
        ] {
            let error = walk(&path, &fence).err().unwrap().to_string();
            assert!(error.contains(words), "{error}");
        }
        // A symbolic link of a folder above resolves to the working copy.
        std::os::unix::fs::symlink(base.join("w"), base.join("alias")).unwrap();
        let error = walk(&base.join("alias/sub"), &fence)
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains("lies in the working copy"), "{error}");
        // A second name that no spelling gives, such as a bind mount, is caught by the
        // device and inode, above PATH and below it.
        std::fs::create_dir_all(base.join("h/w3/sub")).unwrap();
        let meta = std::fs::metadata(base.join("h/w3")).unwrap();
        let by_identity = Fence {
            roots: Vec::new(),
            root_identities: vec![(meta.dev(), meta.ino())],
            moved_identities: Vec::new(),
            protected: Vec::new(),
        };
        for path in [base.join("h/w3/sub"), base.join("h")] {
            let error = walk(&path, &by_identity).err().unwrap().to_string();
            assert!(
                error.contains("is a working copy of this repository"),
                "{error}"
            );
        }
        std::fs::create_dir_all(base.join("r")).unwrap();
        std::fs::write(base.join("r/db"), b"data").unwrap();
        let meta = std::fs::metadata(base.join("r/db")).unwrap();
        let fence = Fence {
            roots: Vec::new(),
            root_identities: Vec::new(),
            moved_identities: Vec::new(),
            protected: vec![(meta.dev(), meta.ino())],
        };
        let error = walk(&base.join("r"), &fence).err().unwrap().to_string();
        assert!(
            error.contains("is the SQLite file of this repository"),
            "{error}"
        );
        let mut head = vec![0u8; 100];
        head[..16].copy_from_slice(SQLITE_HEADER);
        head[68..72].copy_from_slice(&FOSSIL_APPLICATION_ID.to_be_bytes());
        std::fs::create_dir_all(base.join("b")).unwrap();
        std::fs::write(base.join("b/copy.fossil"), &head).unwrap();
        let source = walk(&base.join("b/copy.fossil"), &open_fence()).unwrap();
        let error = source.read(&source.files[0], 1000).unwrap_err().to_string();
        assert!(error.contains("is a Fossil repository"), "{error}");
        std::fs::write(base.join("b/copy.fossil-wal"), b"pages").unwrap();
        let error = walk(&base.join("b"), &open_fence())
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains("copy.fossil-wal is a sidecar"), "{error}");
        // A plain SQLite file of another program is not a Fossil repository.
        head[68..72].copy_from_slice(&[0, 0, 0, 0]);
        std::fs::create_dir_all(base.join("s")).unwrap();
        std::fs::write(base.join("s/other.db"), &head).unwrap();
        std::fs::write(base.join("s/other.db-wal"), b"pages").unwrap();
        let source = walk(&base.join("s"), &open_fence()).unwrap();
        assert_eq!(source.files.len(), 2);
        assert!(source.read(&source.files[0], 1000).is_ok());
    }

    /// A stored device and inode counts only while it can still be the working copy. It
    /// counts when the root path still has it, when the root cannot be read, or when the
    /// folder that has it holds `.gossil`. A folder that took the inode of a deleted
    /// working copy is read.
    #[test]
    fn a_stored_identity_counts_only_while_it_can_be_the_working_copy() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(dir.path()).unwrap();
        let identity = |path: &Path| {
            let meta = std::fs::metadata(path).unwrap();
            (meta.dev(), meta.ino())
        };
        let refusal = |path: &Path, fence: &Fence| {
            walk(path, fence)
                .err()
                .map(|error| error.to_string())
                .unwrap_or_default()
        };
        // The root path is there with its identity, so the identity counts.
        std::fs::create_dir_all(base.join("here/sub")).unwrap();
        let mut fence = open_fence();
        fence.add_root(base.join("here"), identity(&base.join("here")));
        assert_eq!(fence.root_identities, vec![identity(&base.join("here"))]);
        assert!(fence.moved_identities.is_empty());
        // The root path is missing, and a new folder has its inode, as when the file
        // system gives the inode of a deleted working copy to a new folder. The stored
        // identity is injected, so the test needs no luck of the kernel.
        std::fs::create_dir_all(base.join("fresh/sub")).unwrap();
        std::fs::write(base.join("fresh/sub/a"), b"a").unwrap();
        let mut gone = open_fence();
        gone.add_root(base.join("gone"), identity(&base.join("fresh")));
        assert!(gone.root_identities.is_empty());
        assert_eq!(gone.moved_identities, vec![identity(&base.join("fresh"))]);
        for path in [base.join("fresh"), base.join("fresh/sub")] {
            assert_eq!(
                walk(&path, &gone).map(|source| source.files.len()).unwrap(),
                1
            );
            assert_eq!(inside_working_copy(&path, &gone), None);
        }
        // A spelling of the missing root is still refused.
        assert!(
            inside_working_copy(&base.join("gone/x"), &gone)
                .is_some_and(|reason| reason.contains("lies in the working copy"))
        );
        // The moved working copy holds `.gossil`, so its stored identity counts, above
        // PATH and at PATH, for a folder or any other entry of that name.
        for kind in ["folder", "file"] {
            let moved = base.join(format!("moved-{kind}"));
            std::fs::create_dir_all(moved.join("sub")).unwrap();
            if kind == "folder" {
                std::fs::create_dir_all(moved.join(".gossil")).unwrap();
            } else {
                std::fs::write(moved.join(".gossil"), b"x").unwrap();
            }
            let mut fence = open_fence();
            fence.add_root(base.join("gone"), identity(&moved));
            let error = refusal(&moved.join("sub"), &fence);
            assert!(
                error.contains("is a working copy of this repository"),
                "{error}"
            );
            let error = refusal(&moved, &fence);
            assert!(
                error.contains("is a working copy of this repository"),
                "{error}"
            );
        }
        // A new folder at the old root path has another identity. The moved working copy
        // still counts by `.gossil`, the new folder counts by its spelling, and an
        // unrelated folder with the stored inode is read.
        std::fs::create_dir_all(base.join("old")).unwrap();
        let mut fence = open_fence();
        fence.add_root(base.join("old"), identity(&base.join("moved-folder")));
        assert_eq!(
            fence.moved_identities,
            vec![identity(&base.join("moved-folder"))]
        );
        assert!(refusal(&base.join("moved-folder/sub"), &fence).contains("is a working copy"));
        assert!(refusal(&base.join("old"), &fence).contains("lies in the working copy"));
        let mut fence = open_fence();
        fence.add_root(base.join("old"), identity(&base.join("fresh")));
        assert!(walk(&base.join("fresh/sub"), &fence).is_ok());
        // A root that cannot be read for a cause other than a missing path counts. A
        // symbolic link that names itself fails each lookup with `ELOOP`, also for the
        // superuser.
        std::os::unix::fs::symlink(base.join("loop"), base.join("loop")).unwrap();
        let mut fence = open_fence();
        fence.add_root(base.join("loop/w"), identity(&base.join("fresh")));
        assert_eq!(fence.root_identities, vec![identity(&base.join("fresh"))]);
        assert!(refusal(&base.join("fresh/sub"), &fence).contains("is a working copy"));
    }

    /// The count of files, the depth and a name that is not UTF-8 are refused.
    #[test]
    fn the_ceilings_and_names_are_refused() {
        use std::os::unix::ffi::OsStrExt;
        let dir = tempfile::tempdir().unwrap();
        let many = dir.path().join("many");
        std::fs::create_dir_all(&many).unwrap();
        for index in 0..17 {
            std::fs::write(many.join(format!("f{index}")), b"").unwrap();
        }
        let error = walk(&many, &open_fence()).err().unwrap().to_string();
        assert!(error.contains("more than the 16 files"), "{error}");
        let deep = dir.path().join("deep");
        let mut folder = deep.clone();
        for _ in 0..9 {
            folder = folder.join("d");
        }
        std::fs::create_dir_all(&folder).unwrap();
        let error = walk(&deep, &open_fence()).err().unwrap().to_string();
        assert!(error.contains("folders deep"), "{error}");
        let odd = dir.path().join("odd");
        std::fs::create_dir_all(&odd).unwrap();
        std::fs::write(odd.join(std::ffi::OsStr::from_bytes(b"\xff")), b"").unwrap();
        let error = walk(&odd, &open_fence()).err().unwrap().to_string();
        assert!(error.contains("is not UTF-8"), "{error}");
    }

    /// The header check reads the application ID of Fossil, and nothing else.
    #[test]
    fn the_fossil_header_needs_the_application_id() {
        let mut head = vec![0u8; 72];
        assert!(!fossil_header(&head));
        head[..16].copy_from_slice(SQLITE_HEADER);
        assert!(!fossil_header(&head));
        head[68..72].copy_from_slice(&FOSSIL_APPLICATION_ID.to_be_bytes());
        assert!(fossil_header(&head));
        assert!(!fossil_header(&head[..71]));
    }
}
