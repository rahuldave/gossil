//! The post-commit hook of `gos v change hooks show` and `gos v change hooks install`.
//!
//! `show` prints the hook and writes nothing. `install` writes the one hook file
//! `<common Git directory>/hooks/post-commit` (COMP-06 and GIT-05), which is the one place
//! where Gossil writes below a Git directory. It writes no object, ref, index or
//! configuration. It refuses when `core.hooksPath` is or may be set at any level, and when
//! a hook of that name exists with other bytes, and then prints the hook or the lines to add.
//!
//! The write goes by descriptor. The install opens the hooks folder from the common Git
//! directory with no symbolic link followed, and makes it with mode 0755 less the umask when
//! it is missing. It writes the hook to a new temporary name with mode 0755, then links it to
//! `post-commit`. The link fails when that name exists, so the install never replaces a
//! hook. The install then removes the temporary name.
//!
//! The hook runs `gos v change bind --head` with the absolute path of the SQLite file and
//! the root of the worktree that ran the commit. It reads no standard input, prints what
//! bind prints, and exits 0 whatever bind does, so it never makes `git commit` fail.
//!
//! ## Recommendations
//! Keep the hook text in step with the user guides, which show it.
use crate::product::issue::IssueFailure;
use std::ffi::CString;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// The name of the hook that this build installs.
pub(super) const HOOK: &str = "post-commit";

/// The most bytes of an existing hook that install reads to compare with its own.
const READ_CEILING: usize = 1 << 20;

/// Quote a text for a POSIX shell, as one word.
/// # Arguments
/// * `text` - The text.
/// # Returns
/// The text in single quotes, with each `'` written as `'\''`.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// Give the lines of the hook that run Gossil: the commented capture line and the bind line.
/// # Arguments
/// * `repository` - The absolute path of the SQLite file, in UTF-8.
/// # Returns
/// The lines, each with its final newline.
pub(super) fn hook_lines(repository: &str) -> String {
    let repo = quoted(repository);
    format!(
        "# To record files from outside the worktree at each commit, such as the transcripts\n\
         # of an agent, fill in PATH and NAME and remove the # at the start of the next line.\n\
         # gos v capture --from PATH --as NAME --repository {repo} </dev/null\n\
         gos v change bind --head --repository {repo} --path \"$(git rev-parse --show-toplevel)\" </dev/null \\\n\
         \x20 || echo \"gossil: change bind --head failed; bind this commit later with gos v change bind --commit $(git rev-parse HEAD)\" >&2\n"
    )
}

/// Give the whole post-commit hook.
/// # Arguments
/// * `repository` - The absolute path of the SQLite file, in UTF-8.
/// # Returns
/// The text of the hook file.
pub(super) fn hook_text(repository: &str) -> String {
    format!(
        "#!/bin/sh\n\
         # The post-commit hook of Gossil, from gos v change hooks install.\n\
         # It binds the new commit to the current change of this worktree, after a\n\
         # snapshot of the working files of the compartments. It never makes git commit\n\
         # fail: it prints what Gossil says, and exits 0.\n\
         {}\
         exit 0\n",
        hook_lines(repository)
    )
}

/// Give the absolute path of the SQLite file as the hook names it.
/// # Arguments
/// * `repository` - The SQLite file of the command.
/// # Returns
/// Its canonical path.
/// # Errors
/// Refuses with status 74 a path that cannot be read, and with status 78 a path that is
/// not UTF-8 or holds a line break, which a hook cannot name.
pub(super) fn repository_words(repository: &Path) -> Result<String, IssueFailure> {
    let path = match std::fs::canonicalize(repository) {
        Ok(path) => path,
        Err(error) => {
            return Err(failed(
                &format!("the repository {} cannot be read", repository.display()),
                &error,
            ));
        }
    };
    match path.to_str() {
        Some(text) if !text.contains(['\n', '\r']) => Ok(text.to_owned()),
        _ => Err(IssueFailure::new(
            78,
            format!(
                "gossil: the path {} of the repository is not UTF-8 or holds a line break, so a hook cannot name it; move the SQLite file",
                path.display()
            ),
        )),
    }
}

/// What `install` did.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Installed {
    /// It wrote the hook at this path.
    Written(PathBuf),
    /// The hook at this path already held the same bytes, so it wrote nothing.
    Same(PathBuf),
}

/// Build the refusal of an install.
/// # Arguments
/// * `what` - The reason.
/// # Returns
/// The failure with status 78.
fn refused(what: impl std::fmt::Display) -> IssueFailure {
    IssueFailure::new(78, format!("gossil: {what}"))
}

/// Build the failure of a system call.
/// # Arguments
/// * `what` - What failed.
/// * `error` - The error of the call.
/// # Returns
/// The failure with status 74.
fn failed(what: &str, error: &std::io::Error) -> IssueFailure {
    unreadable(format!("{what}: {error}"))
}

/// Build a failure to read or write with status 74.
/// # Arguments
/// * `what` - What failed, and why.
/// # Returns
/// The failure with status 74.
fn unreadable(what: impl std::fmt::Display) -> IssueFailure {
    IssueFailure::new(74, format!("gossil: {what}"))
}

/// Take the result of a system call that gives a new descriptor.
/// # Arguments
/// * `fd` - The result of the call.
/// # Returns
/// The descriptor, which the caller now owns.
/// # Errors
/// Gives the error of the call when `fd` is negative.
fn owned(fd: libc::c_int) -> std::io::Result<OwnedFd> {
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `fd` is a new descriptor that nothing else owns.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// Take the result of a system call that gives 0 on success.
/// # Arguments
/// * `result` - The result of the call.
/// # Returns
/// Success for 0.
/// # Errors
/// Gives the error of the call for each other result.
fn checked(result: libc::c_int) -> std::io::Result<()> {
    if result == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// Turn a name into a C string.
/// # Arguments
/// * `name` - A name with no NUL byte.
/// # Returns
/// The C string.
fn c_name(name: &[u8]) -> CString {
    // Each name here is a fixed name, a temporary name of digits, or a path from the
    // kernel, so none holds a NUL byte.
    CString::new(name).unwrap_or_default()
}

/// Open a folder below a held folder, with no symbolic link followed.
/// # Arguments
/// * `parent` - The held folder.
/// * `name` - The name of the folder.
/// # Returns
/// The open folder.
/// # Errors
/// Gives the error of `openat`.
fn open_folder(parent: &OwnedFd, name: &str) -> std::io::Result<OwnedFd> {
    let name = c_name(name.as_bytes());
    // SAFETY: the descriptor and the name stay live through the call.
    owned(unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    })
}

/// Open the hooks folder of a common Git directory, and make it when it is missing.
/// # Arguments
/// * `common` - The common Git directory.
/// # Returns
/// The open hooks folder.
/// # Errors
/// Refuses with status 78 a hooks entry that is a symbolic link or no folder, and with
/// status 74 each other failure.
fn hooks_folder(common: &Path) -> Result<OwnedFd, IssueFailure> {
    let path = c_name(common.as_os_str().as_bytes());
    let hooks = common.join("hooks");
    let opened = (|| {
        // SAFETY: the name stays live through the call.
        let common_fd = owned(unsafe {
            libc::open(
                path.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        })?;
        match open_folder(&common_fd, "hooks") {
            Err(error) if error.raw_os_error() == Some(libc::ENOENT) => {}
            other => return other,
        }
        let name = c_name(b"hooks");
        // SAFETY: the descriptor and the name stay live through the call.
        match checked(unsafe { libc::mkdirat(common_fd.as_raw_fd(), name.as_ptr(), 0o755) }) {
            Err(error) if error.raw_os_error() != Some(libc::EEXIST) => return Err(error),
            _ => {}
        }
        open_folder(&common_fd, "hooks")
    })();
    match opened {
        Ok(folder) => Ok(folder),
        Err(error) if matches!(error.raw_os_error(), Some(libc::ELOOP | libc::ENOTDIR)) => {
            Err(refused(format!(
                "{} is a symbolic link or no folder, so Gossil does not write a hook there; place the hook yourself",
                hooks.display()
            )))
        }
        Err(error) => Err(failed(
            &format!("{} cannot be opened or made", hooks.display()),
            &error,
        )),
    }
}

/// Read the hook of a name in the hooks folder, with no symbolic link followed.
/// # Arguments
/// * `folder` - The hooks folder.
/// # Returns
/// `None` when no entry has the name, `Some(None)` for an entry that is no regular file, that
/// Git would not run because no one may execute it, or that is over the ceiling, and
/// `Some(Some(bytes))` for a regular file that Git runs.
/// # Errors
/// Gives each other failure of the calls.
fn existing(folder: &OwnedFd) -> std::io::Result<Option<Option<Vec<u8>>>> {
    use std::io::Read;
    let name = c_name(HOOK.as_bytes());
    // SAFETY: the descriptor and the name stay live through the call.
    let opened = owned(unsafe {
        libc::openat(
            folder.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    });
    let mut file = match opened {
        Ok(fd) => std::fs::File::from(fd),
        Err(error) if error.raw_os_error() == Some(libc::ENOENT) => return Ok(None),
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => return Ok(Some(None)),
        Err(error) => return Err(error),
    };
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.permissions().mode() & 0o111 == 0 {
        return Ok(Some(None));
    }
    let mut bytes = Vec::new();
    let ceiling = u64::try_from(READ_CEILING).unwrap_or(u64::MAX);
    (&mut file).take(ceiling + 1).read_to_end(&mut bytes)?;
    Ok(Some((bytes.len() <= READ_CEILING).then_some(bytes)))
}

/// Remove a name from a folder, and ignore a failure.
/// # Arguments
/// * `folder` - The folder.
/// * `name` - The name.
fn remove(folder: &OwnedFd, name: &CString) {
    // SAFETY: the descriptor and the name stay live through the call.
    unsafe {
        libc::unlinkat(folder.as_raw_fd(), name.as_ptr(), 0);
    }
}

/// Write the hook to a temporary name, then link it to the name of the hook.
/// # Arguments
/// * `folder` - The hooks folder.
/// * `text` - The hook.
/// # Returns
/// `true` when the link made the hook, and `false` when an entry of that name appeared.
/// # Errors
/// Gives each failure of the calls. The temporary name is removed in each case.
fn write_new(folder: &OwnedFd, text: &str) -> std::io::Result<bool> {
    use std::io::Write;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos());
    let temporary = c_name(format!(".{HOOK}.gossil-{}-{nanos}", std::process::id()).as_bytes());
    // SAFETY: the descriptor and the name stay live through the call.
    let mut file = std::fs::File::from(owned(unsafe {
        libc::openat(
            folder.as_raw_fd(),
            temporary.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0o755 as libc::c_uint,
        )
    })?);
    let written = (|| {
        file.write_all(text.as_bytes())?;
        // The mask of the process may have cleared bits of 0755.
        // SAFETY: the descriptor stays live through the call.
        checked(unsafe { libc::fchmod(file.as_raw_fd(), 0o755) })?;
        file.sync_all()?;
        let name = c_name(HOOK.as_bytes());
        // SAFETY: the descriptors and the names stay live through the call.
        match checked(unsafe {
            libc::linkat(
                folder.as_raw_fd(),
                temporary.as_ptr(),
                folder.as_raw_fd(),
                name.as_ptr(),
                0,
            )
        }) {
            Err(error) if error.raw_os_error() == Some(libc::EEXIST) => Ok(false),
            other => other.map(|()| true),
        }
    })();
    remove(folder, &temporary);
    // SAFETY: the descriptor stays live through the call.
    unsafe {
        libc::fsync(folder.as_raw_fd());
    }
    written
}

/// Give the refusal of a hook of that name that Gossil did not write.
/// # Arguments
/// * `path` - The path of the hook.
/// * `lines` - The lines to add to it.
/// # Returns
/// The failure with status 78.
fn other_hook(path: &Path, lines: &str) -> IssueFailure {
    refused(format!(
        "{} exists and is not the hook of Gossil with mode 0755, so install does not replace it. Add these lines to it before its end, or remove it and run gos v change hooks install --hook post-commit again:\n{}",
        path.display(),
        lines.trim_end()
    ))
}

/// Install the post-commit hook in the hooks folder of a Git repository.
/// # Arguments
/// * `git` - The Git repository, read through the reader.
/// * `repository` - The absolute path of the SQLite file, in UTF-8.
/// * `env` - The variables that name the system and global configuration files.
/// # Returns
/// Where the hook is, and whether the install wrote it.
/// # Errors
/// Refuses with status 78 a `core.hooksPath` that is or may be set, a hooks entry that is a
/// symbolic link or no folder, and a hook of that name with other bytes, each with the hook
/// or the lines to add. Gives status 74 for each failure to read or write.
pub(super) fn install(
    git: &crate::git_reader::GitRepository,
    repository: &str,
    env: &crate::git_reader::HookConfigEnv,
) -> Result<Installed, IssueFailure> {
    use crate::git_reader::HooksPathCheck;
    let text = hook_text(repository);
    match git.hooks_path_any_level(env).map_err(unreadable)? {
        HooksPathCheck::NotSet => {}
        HooksPathCheck::Set { file, value, .. } => {
            return Err(refused(format!(
                "core.hooksPath is set to {} in {}, so Git runs the hooks of that folder, and Gossil does not write there. Save this hook there as {HOOK}, with mode 0755:\n{}",
                String::from_utf8_lossy(&value),
                file.display(),
                text.trim_end()
            )));
        }
        HooksPathCheck::MaybeSet { file, .. } => {
            return Err(refused(format!(
                "{} has an include, which Gossil does not read, so core.hooksPath may be set and Git may run the hooks of another folder. Save this hook as {HOOK}, with mode 0755, in the folder that Git uses:\n{}",
                file.display(),
                text.trim_end()
            )));
        }
    }
    let path = git.hooks_dir().join(HOOK);
    let folder = hooks_folder(git.common_dir())?;
    let lines = hook_lines(repository);
    let written = match existing(&folder) {
        Ok(Some(Some(bytes))) if bytes == text.as_bytes() => return Ok(Installed::Same(path)),
        Ok(Some(_)) => Ok(false),
        Ok(None) => write_new(&folder, &text),
        Err(error) => Err(error),
    };
    match written {
        Ok(true) => Ok(Installed::Written(path)),
        Ok(false) => Err(other_hook(&path, &lines)),
        Err(error) => Err(failed(
            &format!("{} cannot be read or written", path.display()),
            &error,
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The hook quotes the path of the SQLite file as one word of the shell, and ends with
    /// `exit 0`.
    #[test]
    fn hook_quotes_the_repository_and_exits_0() {
        let text = hook_text("/a/it's here");
        assert!(text.starts_with("#!/bin/sh\n"));
        assert!(text.ends_with("exit 0\n"));
        assert!(text.contains("--repository '/a/it'\\''s here' --path"));
        assert!(text.contains("\n# gos v capture --from PATH --as NAME --repository"));
        assert_eq!(quoted("x"), "'x'");
    }

    /// Set the mode of a folder.
    fn mode(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    /// Open a folder by its path.
    fn held(path: &Path) -> OwnedFd {
        let name = c_name(path.as_os_str().as_bytes());
        // SAFETY: the name stays live through the call.
        owned(unsafe { libc::open(name.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY) }).unwrap()
    }

    /// The path of the SQLite file must exist and be one line of UTF-8.
    #[test]
    fn the_repository_must_exist_and_be_one_line() {
        let temp = tempfile::tempdir().unwrap();
        let missing = repository_words(&temp.path().join("missing")).unwrap_err();
        assert_eq!(missing.status, 74);
        assert!(
            missing.message.contains("cannot be read"),
            "{}",
            missing.message
        );
        let broken = temp.path().join("a\nb");
        std::fs::write(&broken, b"").unwrap();
        let refused = repository_words(&broken).unwrap_err();
        assert_eq!(refused.status, 78);
        assert!(
            refused.message.contains("holds a line break"),
            "{}",
            refused.message
        );
    }

    /// The hooks folder is made when it is missing, and each failure to open or make it
    /// gives status 74.
    #[test]
    fn the_hooks_folder_fails_with_74() {
        let temp = tempfile::tempdir().unwrap();
        let missing = hooks_folder(&temp.path().join("missing")).unwrap_err();
        assert_eq!(missing.status, 74);
        let common = temp.path().join("common");
        std::fs::create_dir(&common).unwrap();
        mode(&common, 0o555);
        let unmade = hooks_folder(&common).unwrap_err();
        mode(&common, 0o755);
        assert_eq!(unmade.status, 74, "{}", unmade.message);
        assert!(
            unmade.message.contains("cannot be opened or made"),
            "{}",
            unmade.message
        );
        hooks_folder(&common).unwrap();
        assert!(common.join("hooks").is_dir());
    }

    /// A folder of the name of the hook is no hook, and a folder that cannot be searched or
    /// written gives the error of the call.
    #[test]
    fn the_hook_entry_is_read_and_written_by_descriptor() {
        let temp = tempfile::tempdir().unwrap();
        let hooks = temp.path().join("hooks");
        std::fs::create_dir_all(hooks.join(HOOK)).unwrap();
        assert_eq!(existing(&held(&hooks)).unwrap(), Some(None));
        assert!(!write_new(&held(&hooks), "x").unwrap());
        std::fs::remove_dir(hooks.join(HOOK)).unwrap();
        mode(&hooks, 0o500);
        let unwritable = write_new(&held(&hooks), "x");
        mode(&hooks, 0o400);
        let unsearchable = existing(&held(&hooks));
        mode(&hooks, 0o755);
        assert!(unwritable.is_err());
        assert!(unsearchable.is_err());
        assert!(write_new(&held(&hooks), "x").unwrap());
        assert_eq!(existing(&held(&hooks)).unwrap(), Some(Some(b"x".to_vec())));
        // Git does not run a hook that no one may execute.
        mode(&hooks.join(HOOK), 0o644);
        assert_eq!(existing(&held(&hooks)).unwrap(), Some(None));
    }
}
