//! Read a repository file that the process may not write.
//!
//! A command that only reads opens such a file with `immutable=1` when its mode has no
//! write bit and its log is missing or empty. Otherwise it opens the file read-only when its
//! log and the index of the log exist, so SQLite keeps its locks and a writer of another
//! process stays safe. In each other case it refuses the read and says why, so that the
//! read makes no file beside the repository. It refuses a command that writes, and says that the
//! file is read-only. It also refuses a command that writes to a file that the process may write,
//! when a `-wal`, `-shm` or `-journal` file beside it is read-only, and names each such file.
//!
//! The caller passes the path after it resolves a symbolic link, because SQLite keeps
//! the log and its index beside the file that the link names.
use super::StorageError;
use std::path::Path;

/// Why the process may not write the repository file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Denied {
    /// The file is on a read-only mount, though another mount may still write it.
    Mount,
    /// The process has no permission to write the file.
    Permission,
}

/// Say whether a failed open of the file for writes shows a file that the process may
/// only read.
/// # Arguments
/// * `error` - The failure of the open.
/// # Returns
/// Why the process may not write, or `None` for any other failure.
pub(super) fn denied(error: &std::io::Error) -> Option<Denied> {
    if error.raw_os_error() == Some(libc::EROFS) {
        Some(Denied::Mount)
    } else if error.kind() == std::io::ErrorKind::PermissionDenied {
        Some(Denied::Permission)
    } else {
        None
    }
}

/// Refuse a command that writes to a file that the process may only read.
/// # Arguments
/// * `path` - The repository file.
/// # Returns
/// The refusal, which names the file and the way out.
pub(super) fn refuse_write(path: &Path) -> StorageError {
    let shown = path.display();
    StorageError::state(format!(
        "the repository file {shown} is read-only, and this command writes to it; make it writable, as with chmod u+w {shown}, or run a command that only reads"
    ))
}

/// Refuse a command that writes to a repository file that the process may write, when
/// a side file of SQLite beside it is read-only.
///
/// A read by another program, such as `sqlite3`, of a repository file that had no write
/// bit leaves its log `-wal` and the index `-shm` of the log with the mode of the file.
/// After a `chmod u+w` of the file alone, SQLite then refuses each write with the bare
/// `attempt to write a readonly database`. The check names the side file and the fix.
/// # Arguments
/// * `path` - The repository file, which the process may write.
/// # Returns
/// Success when each side file that exists may be written.
/// # Errors
/// Refuses each side file, `-wal`, `-shm` or `-journal`, that the process may only read,
/// by name. Leaves each other failure to SQLite, which names it.
pub(super) fn refuse_read_only_sides(path: &Path) -> Result<(), StorageError> {
    // SQLite keeps the side files beside the file that a symbolic link names.
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let blocked: Vec<String> = ["-wal", "-shm", "-journal"]
        .iter()
        .map(|suffix| side(&resolved, suffix))
        .filter(|file| {
            std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(file)
                .is_err_and(|error| denied(&error).is_some())
        })
        .map(|file| file.display().to_string())
        .collect();
    if blocked.is_empty() {
        return Ok(());
    }
    let (named, it, files) = match blocked.as_slice() {
        [one] => (format!("its side file {one} is"), "it", one.clone()),
        many => (
            format!("its side files {} are", many.join(" and ")),
            "them",
            many.join(" "),
        ),
    };
    Err(StorageError::state(format!(
        "the repository file {} may be written, but {named} read-only, so SQLite cannot write the repository. A read of the file by another program, such as sqlite3, while the file was read-only leaves such files. Make {it} writable, as with chmod u+w {files}, as the user who owns {it}, then run the command again",
        path.display()
    )))
}

/// Give the path of a side file of the repository, such as its log `-wal`.
/// # Arguments
/// * `path` - The repository file.
/// * `suffix` - The suffix of the side file.
/// # Returns
/// The path of the side file.
fn side(path: &Path, suffix: &str) -> std::path::PathBuf {
    let mut side = path.as_os_str().to_owned();
    side.push(suffix);
    std::path::PathBuf::from(side)
}

/// Choose how a read opens a file that the process may not write, so that the read
/// makes no file beside it and never reads a state that a writer is changing.
///
/// A read-only open of SQLite makes the log `-wal` and its index `-shm` when they are
/// missing, with the mode of the repository file, and cannot remove them again. Such
/// files would block a later writer. So the read takes the read-only open only when
/// both files exist. It takes the immutable open, which reads the file alone, only
/// when the log is missing or empty and the mode of the file has no write bit, because
/// a read-only mount does not stop a write through another mount.
/// # Arguments
/// * `path` - The repository file.
/// * `denied` - Why the process may not write it.
/// # Returns
/// The mode of the open, or the refusal, which says why and what to do.
/// # Errors
/// Gives the failure to read the facts of the file or of its side files.
pub(super) fn read_mode(
    path: &Path,
    denied: Denied,
) -> Result<Result<crate::storage::FileMode, String>, StorageError> {
    use crate::storage::FileMode;
    let shown = path.display();
    let log = side(path, "-wal");
    let exists = |side: &Path| match std::fs::metadata(side) {
        Ok(facts) => Ok(Some(facts.len())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(StorageError::caused(
            "repository side file unavailable",
            error,
        )),
    };
    let frames = exists(&log)?;
    let index = exists(&side(path, "-shm"))?.is_some();
    if frames.is_some_and(|size| size > 0) {
        if index {
            return Ok(Ok(FileMode::ReadOnly));
        }
        return Ok(Err(format!(
            "the repository file {shown} is read-only, and its write-ahead log {} holds changes that are not yet in the file. A read cannot use the log without its index, {shown}-shm, which it may not make. Make the file writable, run gos v verify --repository {shown} once, which moves the log into the file, then make the file read-only again",
            log.display()
        )));
    }
    let facts = std::fs::metadata(path)
        .map_err(|error| StorageError::caused("local repository file unavailable", error))?;
    use std::os::unix::fs::PermissionsExt;
    // A read-only mount does not stop a write through another mount, so only the mode of
    // the file tells that no process writes it.
    if facts.permissions().mode() & 0o222 == 0 {
        return Ok(Ok(FileMode::Immutable));
    }
    if frames.is_some() && index {
        return Ok(Ok(FileMode::ReadOnly));
    }
    if denied == Denied::Mount {
        return Ok(Err(format!(
            "the repository file {shown} is on a read-only mount, but its mode lets a process write it, maybe through another mount. A read beside such a writer needs the log of the file and its index, which this read may not make. Read a copy of the file, or remove the write bits of the file, as with chmod a-w {shown}, where it is writable"
        )));
    }
    Ok(Err(format!(
        "the repository file {shown} is read-only for this user, but another user may write it. A read beside such a writer needs the log of the file and its index, which this user may not make, because files of this user would then block the writes of the other. Read the file as a user who may write it, or read a copy of it"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A read-only mount and a denied permission each show a read-only file, and other
    /// failures do not.
    #[test]
    fn denied_tells_the_two_causes_apart() {
        assert_eq!(
            denied(&std::io::Error::from_raw_os_error(libc::EROFS)),
            Some(Denied::Mount)
        );
        assert_eq!(
            denied(&std::io::Error::from_raw_os_error(libc::EACCES)),
            Some(Denied::Permission)
        );
        assert_eq!(
            denied(&std::io::Error::from_raw_os_error(libc::ENOENT)),
            None
        );
    }

    /// One read-only side file is named alone, with the fix for it.
    #[test]
    fn one_read_only_side_file_is_named_alone() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("r.gossil");
        std::fs::write(&file, b"x").unwrap();
        let log = temp.path().join("r.gossil-wal");
        std::fs::write(&log, b"").unwrap();
        std::fs::set_permissions(&log, std::fs::Permissions::from_mode(0o400)).unwrap();
        let text = refuse_read_only_sides(&file)
            .err()
            .map(|error| error.operation)
            .unwrap_or_default();
        // A user who writes any file, such as root, sees no refusal here.
        let named = text.contains("its side file ")
            && text.contains("is read-only")
            && text.contains("Make it writable");
        assert!(text.is_empty() || named, "{text}");
    }

    /// A side file that cannot be read about, and a repository file that is gone, are
    /// failures of the file system, not choices of a mode.
    #[test]
    fn read_mode_names_a_failure_of_the_file_system() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        // Only the log exists, so the facts of the repository file are missing.
        let gone = temp.path().join("gone.gossil");
        std::fs::write(temp.path().join("gone.gossil-wal"), b"").unwrap();
        let error = read_mode(&gone, Denied::Permission).unwrap_err();
        assert_eq!(error.operation, "local repository file unavailable");
        // A folder that may not be searched hides the facts of the log.
        let closed = temp.path().join("closed");
        std::fs::create_dir(&closed).unwrap();
        std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o000)).unwrap();
        let hidden = read_mode(&closed.join("r.gossil"), Denied::Permission);
        std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o755)).unwrap();
        // A user who reads any folder, such as root, sees no failure here.
        let operation = hidden.err().map(|error| error.operation);
        assert!(
            operation.is_none() || operation.as_deref() == Some("repository side file unavailable"),
            "{operation:?}"
        );
    }

    /// The read makes no file. It opens the file immutable when its mode has no write bit and
    /// the log is empty, read-only when the log and its index exist, and refuses otherwise.
    #[test]
    fn read_mode_makes_no_file_beside_the_repository() {
        use crate::storage::FileMode;
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("r.gossil");
        std::fs::write(&file, b"x").unwrap();
        let mode =
            |bits| std::fs::set_permissions(&file, std::fs::Permissions::from_mode(bits)).unwrap();
        let chosen = |denied| read_mode(&file, denied).unwrap();
        mode(0o444);
        assert_eq!(chosen(Denied::Permission), Ok(FileMode::Immutable));
        mode(0o464);
        let refused = chosen(Denied::Permission).unwrap_err();
        assert!(refused.contains("another user may write it"), "{refused}");
        let refused = chosen(Denied::Mount).unwrap_err();
        assert!(refused.contains("on a read-only mount"), "{refused}");
        let log = temp.path().join("r.gossil-wal");
        let index = temp.path().join("r.gossil-shm");
        std::fs::write(&log, b"").unwrap();
        assert!(chosen(Denied::Permission).is_err());
        std::fs::write(&index, b"").unwrap();
        assert_eq!(chosen(Denied::Permission), Ok(FileMode::ReadOnly));
        mode(0o444);
        assert_eq!(chosen(Denied::Permission), Ok(FileMode::Immutable));
        std::fs::write(&log, b"frames").unwrap();
        assert_eq!(chosen(Denied::Permission), Ok(FileMode::ReadOnly));
        std::fs::remove_file(&index).unwrap();
        let refused = chosen(Denied::Mount).unwrap_err();
        assert!(refused.contains("r.gossil-wal holds changes"), "{refused}");
        assert!(refused.contains("gos v verify --repository"), "{refused}");
        assert!(
            refuse_write(&file)
                .operation
                .contains("is read-only, and this command writes")
        );
    }
}
