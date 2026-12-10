//! Copy the repository into a backup file, or restore a backup, with `backup`.
//!
//! `gos v backup --repository REPO FILE` makes the copy that `fossil backup` makes,
//! safe beside a writer of another process. `--overwrite` replaces an existing file,
//! and with a folder as the target, the backup gets the name of the repository file.
//! `--overwrite` first runs the full proof of `gos v verify`, and refuses a repository that
//! the proof refuses.
//! `gos v backup --repository REPO --restore BACKUP` writes the backup over the
//! repository through SQLite, so a write-ahead log beside the file stays valid. The
//! repository keeps its lock against stock Fossil, or takes the lock of the backup
//! when the file was missing. The restore prints the lock state when it differs from
//! the backup, or when the file was missing.
//!
//! A backup holds every private file, check-in and task of the repository. The
//! command says so after each backup.
//!
//! ## Recommendations
//! Keep the words of each refusal of the storage layer, and keep the warning about
//! private data in the output of each backup.
use crate::storage::{BackupSummary, RestoreSummary};
use std::{ffi::OsString, io::Write, path::PathBuf};

/// Preserve adapter, storage and filesystem failures through one private result type.
type Error = Box<dyn std::error::Error>;

/// The usage lines, which help and every usage error print.
pub(crate) const USAGE: &str = "Usage: gossil vcs backup --repository REPO [--overwrite] FILE|DIRECTORY\n       gossil vcs backup --repository REPO --restore BACKUP";

/// The warning after each backup.
const PRIVATE: &str = "The backup holds every private file, check-in and task of the repository. Keep it private: never push it, serve it or put it where others can read it.";

/// The parsed arguments of one call.
#[derive(Debug, PartialEq)]
enum Request {
    /// A lone `--help` or `-h`.
    Help,
    /// Copy the repository into a backup.
    Backup {
        /// The repository file.
        repository: PathBuf,
        /// The backup file, or a folder for it.
        target: PathBuf,
        /// Replace an existing backup file.
        overwrite: bool,
    },
    /// Write a backup over the repository.
    Restore {
        /// The repository file.
        repository: PathBuf,
        /// The backup file.
        backup: PathBuf,
    },
}

/// Parse the arguments after `backup`, before any file is read.
/// # Arguments
/// * `args` - The arguments after the command name.
/// # Returns
/// Help, a backup or a restore.
/// # Errors
/// Refuses an unknown or repeated option, a missing value or target, an empty value,
/// a second target, and `--restore` with `--overwrite` or a target.
fn request(args: &[OsString]) -> Result<Request, String> {
    if matches!(args, [arg] if arg == "--help" || arg == "-h") {
        return Ok(Request::Help);
    }
    let (mut repository, mut restore, mut target, mut overwrite) = (None, None, None, false);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let slot = if arg == "--repository" && repository.is_none() {
            &mut repository
        } else if arg == "--restore" && restore.is_none() {
            &mut restore
        } else if arg == "--overwrite" && !overwrite {
            overwrite = true;
            continue;
        } else if !arg.to_string_lossy().starts_with('-') && target.is_none() && !arg.is_empty() {
            target = Some(PathBuf::from(arg));
            continue;
        } else {
            return Err(USAGE.into());
        };
        let value = args.next().ok_or_else(|| USAGE.to_owned())?;
        if value.is_empty() {
            return Err(USAGE.into());
        }
        *slot = Some(PathBuf::from(value));
    }
    let repository = repository.ok_or_else(|| USAGE.to_owned())?;
    match (restore, target) {
        (Some(backup), None) if !overwrite => Ok(Request::Restore { repository, backup }),
        (None, Some(target)) => Ok(Request::Backup {
            repository,
            target,
            overwrite,
        }),
        _ => Err(USAGE.into()),
    }
}

/// Give the text of a backup.
/// # Arguments
/// * `summary` - What the backup wrote.
/// # Returns
/// Two lines: the file, its size and the repository, then the warning.
fn backed_up(summary: &BackupSummary) -> String {
    format!(
        "Backed up repository {} to {} ({} bytes)\n{PRIVATE}\n",
        summary.repository_id,
        summary.file.display(),
        summary.bytes
    )
}

/// Give the text of a restore.
/// # Arguments
/// * `summary` - What the restore wrote.
/// * `repository` - The repository file.
/// * `backup` - The backup file.
/// # Returns
/// The repository and the backup, the copy from before the restore, a line for each
/// checkout that the backup lacks, a line on the lock against stock Fossil when the
/// repository keeps a state that differs from the backup or the file was missing, and
/// the proof to run.
fn restored(
    summary: &RestoreSummary,
    repository: &std::path::Path,
    backup: &std::path::Path,
) -> String {
    let repository = repository.display();
    let mut text = format!(
        "Restored repository {} at {repository} from {}\n",
        summary.repository_id,
        backup.display()
    );
    if let Some(kept) = &summary.kept {
        text.push_str(&format!(
            "The repository from before the restore is in {}; it holds all private data, so remove it once the restore is right\n",
            kept.display()
        ));
    }
    for removed in &summary.removed {
        text.push_str(&format!(
            "Removed {}, a copy of a backup that a restore which stopped left behind\n",
            removed.display()
        ));
    }
    if let (Some(root), Some(kept)) = (&summary.inside_checkout, &summary.kept) {
        text.push_str(&format!(
            "Warning: the repository file is in the folder of the checkout at {}, so the copy {} is there too. gos v add skips such a copy by its name, but keep the repository and its copies out of every checkout folder\n",
            root.display(),
            kept.display()
        ));
    }
    for checkout in &summary.lost_checkouts {
        text.push_str(&format!(
            "Checkout {checkout} is not in the backup. To use its folder again, remove the .gossil folder in it, then run gos v open --repository {repository} --checkout {checkout} --root . there\n"
        ));
    }
    match (summary.kept.is_some(), summary.locked, summary.backup_locked) {
        (false, true, _) => text.push_str(&format!(
            "The restored repository is locked against stock Fossil, as the backup is. Run gos v unlock --repository {repository} to unlock it\n"
        )),
        (false, false, _) => text.push_str(&format!(
            "The restored repository is not locked against stock Fossil, as the backup is not. On a server, run gos v lock --repository {repository} to lock it\n"
        )),
        (true, true, false) => text.push_str(
            "The repository stays locked against stock Fossil, though the backup is not locked\n",
        ),
        (true, false, true) => text.push_str(&format!(
            "The repository stays unlocked against stock Fossil, though the backup is locked. Run gos v lock --repository {repository} to lock it\n"
        )),
        _ => {}
    }
    text.push_str(&format!(
        "Work recorded after the backup is gone from the repository, and each checkout keeps its files. gos v status shows a file changed after the backup as E, and a deleted file as !. Run gos v rm again for each file removed after the backup, and gos v add for each file added after it. Run gos v verify --repository {repository} to prove the history\n"
    ));
    text
}

/// Run `vcs backup` with the arguments after its name.
/// # Arguments
/// * `args` - The arguments after `backup`.
/// # Returns
/// Nothing, after the text on stdout.
/// # Errors
/// Gives a usage error, and every refusal of the backup or the restore. A lock that
/// stays held past the busy timeout is tried once more.
pub(crate) fn run(args: &[OsString]) -> Result<(), Error> {
    let request = request(args)?;
    let text = match request {
        Request::Help => format!("{USAGE}\n"),
        Request::Backup {
            repository,
            target,
            overwrite,
        } => {
            let summary = block_on(|| {
                let (repository, target) = (repository.clone(), target.clone());
                async move {
                    // The note of an unfinished wipe. A backup copies no free page.
                    drop(
                        crate::vcs_open::open_owner(
                            &repository,
                            crate::vcs_open::limits(),
                            crate::vcs_open::Access::Read,
                        )
                        .await?,
                    );
                    crate::storage::backup(
                        &repository,
                        &target,
                        overwrite,
                        crate::vcs_open::limits(),
                    )
                    .await
                }
            })?;
            backed_up(&summary)
        }
        Request::Restore { repository, backup } => {
            let summary = block_on(|| {
                let (repository, backup) = (repository.clone(), backup.clone());
                async move {
                    crate::storage::restore(&backup, &repository, crate::vcs_open::limits()).await
                }
            })?;
            // The restore keeps the row of an unfinished wipe of the old SQLite file, whose
            // WAL can still hold purged bytes, so the wipe runs again now, as in each write.
            // The retry runs outside `retry_locked`, so that a lock timeout here never runs
            // the restore twice.
            let wiped = if summary.unwiped {
                tokio::runtime::Builder::new_current_thread()
                    .build()?
                    .block_on(crate::vcs_open::open_owner(
                        &repository,
                        crate::vcs_open::limits(),
                        crate::vcs_open::Access::Write,
                    ))
                    .map(drop)
            } else {
                Ok(())
            };
            // Each line names full paths, so that a command that it gives runs in the
            // folder of any checkout.
            let full = |path: &PathBuf| std::fs::canonicalize(path).unwrap_or(path.clone());
            let mut summary = summary;
            summary.kept = summary.kept.as_ref().map(full);
            // The restore is done, so its lines come first, then a failed open.
            let text = restored(&summary, &full(&repository), &full(&backup));
            std::io::stdout().lock().write_all(text.as_bytes())?;
            wiped?;
            String::new()
        }
    };
    std::io::stdout().lock().write_all(text.as_bytes())?;
    Ok(())
}

/// Run one attempt, and once more after a lock timeout.
/// # Arguments
/// * `attempt` - Makes the future of one attempt.
/// # Returns
/// The result of the attempt.
/// # Errors
/// Gives the failure of the runtime or of the last attempt.
fn block_on<T, F>(attempt: impl FnMut() -> F) -> Result<T, Error>
where
    F: std::future::Future<Output = Result<T, crate::storage::StorageError>>,
{
    Ok(tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(crate::vcs_open::retry_locked(attempt, |error| {
            crate::vcs_open::is_locked(error)
        }))?)
}

#[cfg(test)]
/// Check the argument grammar without storage.
mod tests {
    use super::*;

    /// Turn string slices into arguments.
    fn os(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    /// Help, a backup in any order, a restore, and each refused form.
    /// # Panics
    /// Panics if a form parses differently.
    #[test]
    fn the_grammar_takes_a_backup_or_a_restore() {
        assert_eq!(request(&os(&["-h"])), Ok(Request::Help));
        assert_eq!(request(&os(&["--help"])), Ok(Request::Help));
        assert_eq!(
            request(&os(&["b.gossil", "--overwrite", "--repository", "r"])),
            Ok(Request::Backup {
                repository: "r".into(),
                target: "b.gossil".into(),
                overwrite: true
            })
        );
        assert_eq!(
            request(&os(&["--repository", "r", "--restore", "b"])),
            Ok(Request::Restore {
                repository: "r".into(),
                backup: "b".into()
            })
        );
        for refused in [
            &[][..],
            &["b"],
            &["--repository", "r"],
            &["--repository"],
            &["--repository", "", "b"],
            &["--repository", "r", "b", "c"],
            &["--repository", "r", "--restore", "b", "c"],
            &["--repository", "r", "--restore", "b", "--overwrite"],
            &["--repository", "r", "--overwrite", "--overwrite", "b"],
            &["--repository", "r", "-R", "b"],
            &["--help", "--repository", "r", "b"],
        ] {
            assert_eq!(request(&os(refused)), Err(USAGE.into()), "{refused:?}");
        }
    }

    /// The text of a backup warns about private data, and the text of a restore names
    /// each lost checkout.
    /// # Panics
    /// Panics if a line is missing.
    #[test]
    fn the_text_warns_and_names_lost_checkouts() {
        let text = backed_up(&BackupSummary {
            file: "/b/r.gossil".into(),
            bytes: 9,
            repository_id: "abc".into(),
        });
        assert!(text.starts_with("Backed up repository abc to /b/r.gossil (9 bytes)\n"));
        assert!(text.contains("never push it"));
        let kept = Some(std::path::PathBuf::from(
            "r.gossil.before-restore-20261207T101500Z",
        ));
        let summary = |kept: Option<std::path::PathBuf>, locked: bool, backup_locked: bool| {
            restored(
                &RestoreSummary {
                    repository_id: "abc".into(),
                    lost_checkouts: vec!["late".into()],
                    kept,
                    locked,
                    backup_locked,
                    removed: Vec::new(),
                    inside_checkout: None,
                    unwiped: false,
                },
                std::path::Path::new("r.gossil"),
                std::path::Path::new("b.gossil"),
            )
        };
        let text = summary(kept.clone(), false, false);
        assert!(text.contains("Checkout late is not in the backup"));
        assert!(text.contains("before the restore is in r.gossil.before-restore-20261207T101500Z"));
        assert!(text.contains("gos v verify --repository r.gossil"));
        // A restore that keeps the state of both the repository and the backup says
        // nothing of the lock.
        for state in [false, true] {
            assert!(!summary(kept.clone(), state, state).contains("stock Fossil"));
        }
        for (kept, locked, backup_locked, line) in [
            (
                kept.clone(),
                true,
                false,
                "The repository stays locked against stock Fossil, though the backup is not locked\n",
            ),
            (
                kept,
                false,
                true,
                "The repository stays unlocked against stock Fossil, though the backup is locked. Run gos v lock --repository r.gossil to lock it\n",
            ),
            (
                None,
                true,
                true,
                "The restored repository is locked against stock Fossil, as the backup is. Run gos v unlock --repository r.gossil to unlock it\n",
            ),
            (
                None,
                false,
                false,
                "The restored repository is not locked against stock Fossil, as the backup is not. On a server, run gos v lock --repository r.gossil to lock it\n",
            ),
        ] {
            let text = summary(kept, locked, backup_locked);
            assert!(text.contains(line), "{text}");
            assert!(text.ends_with("to prove the history\n"), "{text}");
        }
        // A restore names each stale copy that it removed, and warns when the
        // repository lies in a checkout.
        let text = restored(
            &RestoreSummary {
                repository_id: "abc".into(),
                lost_checkouts: Vec::new(),
                kept: Some("/w/r.gossil.before-restore-20261207T101500Z".into()),
                locked: false,
                backup_locked: false,
                removed: vec!["/w/.restore-12-34".into()],
                inside_checkout: Some("/w".into()),
                unwiped: false,
            },
            std::path::Path::new("/w/r.gossil"),
            std::path::Path::new("b.gossil"),
        );
        assert!(
            text.contains("Removed /w/.restore-12-34, a copy of a backup"),
            "{text}"
        );
        assert!(
            text.contains("Warning: the repository file is in the folder of the checkout at /w, so the copy /w/r.gossil.before-restore-20261207T101500Z is there too"),
            "{text}"
        );
    }
}
