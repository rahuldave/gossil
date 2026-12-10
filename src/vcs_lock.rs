//! Lock a repository against stock Fossil with `lock`, and drop the lock with `unlock`.
//!
//! `gos v lock --repository REPO` adds the trigger that makes every stock Fossil
//! command that opens REPO as a repository exit with `not a valid repository`.
//! `gos v unlock --repository REPO` drops it, and `gos v lock --status --repository REPO`
//! prints the state and changes nothing. Each needs only the repository, so they
//! run on a server that holds no checkout. Lock and unlock are writes, and each says what it did.
//! A second call in the same state changes nothing and says so.
//!
//! ## Recommendations
//! Keep the text of `LOCKED` in step with the section "Lock the Gossil file on a
//! server or an agent host" of `docs/fossil.md`, and with the transcript of the
//! section "Lock the repository against stock Fossil" of `docs/tutorial.md`. Keep the
//! exit statuses those of `verify`.
use crate::storage::{FossilLock, StorageError};
use crate::vcs_open::Access;
use std::{ffi::OsString, io::Write, path::PathBuf, process::ExitCode};

/// The text after a lock, which says what stops working and what the lock does not stop.
const LOCKED: &str = "\
Stock Fossil now refuses to open this file as a repository, with \"not a valid repository\".
These stop working on this file:
  - every fossil command that opens it as a repository, such as timeline, info, ui,
    server, http, sql, rebuild, export and scrub, and fossil all rebuild skips it
  - fossil clone, pull, push and sync with this file, so a teammate cannot clone it
    or sync a clone with it; each clone keeps its own copy
  - a stock checkout of this file: its files stay, but status, commit and update refuse
The lock does not stop these:
  - sqlite3, or any other program that reads SQLite, reads every row
  - a copy of the file, made by cp or left by a failed fossil clone, holds every row;
    the copy stays locked
  - stock commands that take the file as a plain path, such as fossil uv add FILE,
    which stores the bytes of the file in another repository, and
    fossil test-without-rowid FILE, which rewrites tables so that gos refuses the file
  - fossil login-group join FILE in another repository, which writes rows into the
    config and user tables of this file, and the setting email-send-db set to this file
  - fossil server or fossil http on a folder that holds the file, which lists its name,
    its project name and the age of its newest check-in, private ones included
gos reads and writes the file as before. Run gos v unlock to let stock Fossil open it again.
";

/// The text after an unlock.
const UNLOCKED: &str = "\
Stock Fossil can open this file again. Its reads show the private history, and some of
its commands drop the Gossil tables; docs/fossil.md says which commands are safe.
";

/// The parsed arguments of one call.
#[derive(Debug, PartialEq)]
enum Request {
    /// A lone `--help` or `-h`.
    Help,
    /// Bring the repository to the state of the command.
    Set {
        /// The repository file.
        repository: PathBuf,
    },
    /// Print the lock state, for `lock --status`, and change nothing.
    Status {
        /// The repository file.
        repository: PathBuf,
    },
}

/// Give the usage line of the command.
/// # Arguments
/// * `state` - [`FossilLock::Locked`] for `lock`, and [`FossilLock::Unlocked`] for `unlock`.
/// # Returns
/// The usage line, without a final newline.
fn usage(state: FossilLock) -> &'static str {
    match state {
        FossilLock::Locked => "Usage: gossil vcs lock [--status] --repository REPO",
        FossilLock::Unlocked => "Usage: gossil vcs unlock --repository REPO",
    }
}

/// Parse the arguments after `lock` or `unlock`, before any file is read.
/// # Arguments
/// * `args` - The arguments after the command name.
/// * `state` - The state that the command sets.
/// # Returns
/// Help, a request to set the state of the repository, or, for `lock --status`, a
/// request to print that state.
/// # Errors
/// Refuses an unknown, repeated or missing option, a missing or empty value, and a
/// value that is not UTF-8 or holds NUL.
fn request(args: &[OsString], state: FossilLock) -> Result<Request, String> {
    if matches!(args, [arg] if arg == "--help" || arg == "-h") {
        return Ok(Request::Help);
    }
    let mut repository = None;
    let mut status = false;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--status" && state == FossilLock::Locked && !status {
            status = true;
            continue;
        }
        if arg != "--repository" || repository.is_some() {
            return Err(usage(state).into());
        }
        let value = args.next().ok_or_else(|| usage(state).to_owned())?;
        let text = value.to_str().ok_or("repository path must be UTF-8")?;
        if text.is_empty() || text.contains('\0') {
            return Err(usage(state).into());
        }
        repository = Some(PathBuf::from(text));
    }
    let repository = repository.ok_or_else(|| usage(state).to_owned())?;
    Ok(if status {
        Request::Status { repository }
    } else {
        Request::Set { repository }
    })
}

/// A failed call, with its exit status and its diagnostic.
struct Failure {
    /// The exit status of CLI-05.
    status: u8,
    /// The diagnostic line for stderr.
    message: String,
    /// Whether a SQLite lock timeout or `SQLITE_PROTOCOL` caused the failure.
    locked: bool,
}

/// Give the failure of a write to stdout, or of the runtime, with status 1.
/// # Arguments
/// * `error` - The failure of the operating system.
/// # Returns
/// The failure, which names the error.
fn io_failure(error: std::io::Error) -> Failure {
    Failure {
        status: 1,
        message: format!("gossil: unable to write the result: {error}"),
        locked: false,
    }
}

/// Lock or unlock on a runtime of this thread, once more after a held lock.
/// # Arguments
/// * `repository` - The repository file.
/// * `state` - The new state.
/// # Returns
/// The text to print.
/// # Errors
/// Gives the failure of the runtime, and each refusal of [`set`].
fn blocking(repository: std::path::PathBuf, state: FossilLock) -> Result<String, Failure> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .map_err(io_failure)?;
    runtime.block_on(crate::vcs_open::retry_locked(
        || set(repository.clone(), state),
        |failure: &Failure| failure.status == 74 && failure.locked,
    ))
}

impl From<StorageError> for Failure {
    /// Map a storage refusal to status 74, or to 78 for an older catalog or lost tables.
    /// # Arguments
    /// * `error` - The refusal.
    /// # Returns
    /// The failure with the refusal as its message.
    fn from(error: StorageError) -> Self {
        Self {
            status: if crate::storage::unusable(&error) {
                78
            } else {
                74
            },
            message: error.to_string(),
            locked: crate::vcs_open::is_locked(&error),
        }
    }
}

/// Open the repository and bring it to `state`.
/// # Arguments
/// * `repository` - The repository file.
/// * `state` - The state that the command sets.
/// # Returns
/// The text that says what the call did, with a final newline.
/// # Errors
/// Gives 74 for a refused open or write, and 78 for an older catalog or lost tables.
async fn set(repository: PathBuf, state: FossilLock) -> Result<String, Failure> {
    let limits = crate::vcs_open::limits();
    let mut owner = crate::vcs_open::open_owner(&repository, limits, Access::Write).await?;
    let changed = owner.set_fossil_lock(state, limits).await?;
    let name = repository.display();
    Ok(match (state, changed) {
        (FossilLock::Locked, true) => format!("locked {name} against stock Fossil\n{LOCKED}"),
        (FossilLock::Locked, false) => {
            format!("{name} is already locked against stock Fossil; nothing changed\n")
        }
        (FossilLock::Unlocked, true) => format!("unlocked {name}\n{UNLOCKED}"),
        (FossilLock::Unlocked, false) => format!("{name} is not locked; nothing changed\n"),
    })
}

/// Read the lock state of the repository, as `gos v info` gives it, and change nothing.
/// # Arguments
/// * `repository` - The repository file.
/// # Returns
/// Two lines: the repository as a JSON string, and `fossil-lock: locked` or
/// `fossil-lock: unlocked`.
/// # Errors
/// Gives 74 for a refused open, and 78 for an older catalog or lost tables.
async fn status(repository: PathBuf) -> Result<String, Failure> {
    let limits = crate::vcs_open::limits();
    let mut owner = crate::vcs_open::open_owner(&repository, limits, Access::Read).await?;
    let state = owner.fossil_lock(limits).await?;
    // A string always serializes, and the parser took only a UTF-8 path.
    let shown = serde_json::to_string(&repository.to_string_lossy()).unwrap_or_default();
    Ok(format!(
        "repository: {shown}\nfossil-lock: {}\n",
        state.word()
    ))
}

/// Run `vcs lock` or `vcs unlock` with the arguments after its name.
/// # Arguments
/// * `args` - The arguments after `lock` or `unlock`.
/// * `state` - [`FossilLock::Locked`] for `lock`, and [`FossilLock::Unlocked`] for `unlock`.
/// # Returns
/// 0 after the text on stdout. Otherwise the status after one line on stderr: 1 for a
/// usage error or a failed write of the text, 74 for a refused open or write, and 78
/// for an older catalog or lost tables.
pub(crate) fn run(args: &[OsString], state: FossilLock) -> ExitCode {
    let result = match request(args, state) {
        Err(message) => Err(Failure {
            status: 1,
            message,
            locked: false,
        }),
        Ok(Request::Help) => Ok(format!("{}\n", usage(state))),
        Ok(Request::Set { repository }) => blocking(repository, state),
        Ok(Request::Status { repository }) => tokio::runtime::Builder::new_current_thread()
            .build()
            .map_err(io_failure)
            .and_then(|runtime| {
                runtime.block_on(crate::vcs_open::retry_locked(
                    || status(repository.clone()),
                    |failure: &Failure| failure.status == 74 && failure.locked,
                ))
            }),
    };
    let result = result.and_then(|text| {
        std::io::stdout()
            .lock()
            .write_all(text.as_bytes())
            .map_err(io_failure)
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            eprintln!("{}", failure.message);
            ExitCode::from(failure.status)
        }
    }
}

#[cfg(test)]
/// Check the argument grammar without storage.
mod tests {
    use super::*;

    /// Make owned arguments from text.
    /// # Arguments
    /// * `values` - The arguments.
    /// # Returns
    /// The arguments as `OsString`s.
    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    /// Only `--repository REPO`, once, or a lone help flag, is accepted.
    #[test]
    fn the_grammar_takes_one_repository() {
        for state in [FossilLock::Locked, FossilLock::Unlocked] {
            assert_eq!(
                request(&args(&["--repository", "r.fossil"]), state),
                Ok(Request::Set {
                    repository: PathBuf::from("r.fossil")
                })
            );
            assert_eq!(request(&args(&["-h"]), state), Ok(Request::Help));
            let status = request(&args(&["--status", "--repository", "r.fossil"]), state);
            let after = request(&args(&["--repository", "r.fossil", "--status"]), state);
            assert_eq!(status, after);
            if state == FossilLock::Locked {
                assert_eq!(
                    status,
                    Ok(Request::Status {
                        repository: PathBuf::from("r.fossil")
                    })
                );
                let twice = ["--status", "--status", "--repository", "r.fossil"];
                assert!(request(&args(&twice), state).is_err());
                assert!(request(&args(&["--status"]), state).is_err());
            } else {
                assert_eq!(status, Err(usage(state).to_owned()));
            }
            assert_eq!(request(&args(&["--help"]), state), Ok(Request::Help));
            for bad in [
                vec![],
                vec!["--repository"],
                vec!["--repository", ""],
                vec!["--repository", "a", "--repository", "b"],
                vec!["--checkout", "work"],
                vec!["--repository", "a", "--checkout", "work"],
                vec!["r.fossil"],
                vec!["--help", "--repository", "a"],
            ] {
                assert_eq!(request(&args(&bad), state), Err(usage(state).to_owned()));
            }
            use std::os::unix::ffi::OsStringExt;
            let error = request(
                &[
                    OsString::from("--repository"),
                    OsString::from_vec(vec![0xff]),
                ],
                state,
            )
            .unwrap_err();
            assert!(error.contains("UTF-8"));
        }
        assert!(usage(FossilLock::Locked).contains(" lock "));
        assert!(usage(FossilLock::Unlocked).contains(" unlock "));
    }
}
