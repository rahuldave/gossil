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
//! A restore can go back to an older list of path patterns, so it writes the restore
//! guard, and Gossil writes nothing public while the guard stands.
//! `gos v backup --repository REPO --restore-done` lists, for each working copy, each
//! working file that no pattern claims now and that the working copy does not track as
//! recorded code, with the commands that keep it private. With `--yes` it then clears
//! the guard.
//!
//! A backup holds every private file, check-in and task of the repository. The
//! command says so after each backup.
//!
//! ## Recommendations
//! Keep the words of each refusal of the storage layer, and keep the warning about
//! private data in the output of each backup.
use crate::storage::{
    BackupSummary, RestoreCheck, RestoreSummary, UnclaimedKind, WorkingCopyFiles,
};
use crate::vcs_tracking::{glob_literal, shell_quote};
use std::{ffi::OsString, io::Write, path::PathBuf};

/// Preserve adapter, storage and filesystem failures through one private result type.
type Error = Box<dyn std::error::Error>;

/// The usage lines, which help and every usage error print.
pub(crate) const USAGE: &str = "Usage: gossil vcs backup --repository REPO [--overwrite] FILE|DIRECTORY\n       gossil vcs backup --repository REPO --restore BACKUP\n       gossil vcs backup --repository REPO --restore-done [--yes]";

/// The warning after each backup.
const PRIVATE: &str = "The backup holds every private file, check-in and task of the repository. Keep it private: never push it, serve it or put it where others can read it.\nThe backup holds a restore guard: a repository restored or copied from it writes nothing public until gos v backup --restore-done --yes clears the guard.";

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
    /// List the working files to check after a restore, and with `yes` clear the guard.
    RestoreDone {
        /// The repository file.
        repository: PathBuf,
        /// Clear the guard after the list.
        yes: bool,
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
    let (mut done, mut yes) = (false, false);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let slot = if arg == "--repository" && repository.is_none() {
            &mut repository
        } else if arg == "--restore" && restore.is_none() {
            &mut restore
        } else if arg == "--overwrite" && !overwrite {
            overwrite = true;
            continue;
        } else if arg == "--restore-done" && !done {
            done = true;
            continue;
        } else if arg == "--yes" && !yes {
            yes = true;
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
    match (restore, target, done) {
        (None, None, true) if !overwrite => Ok(Request::RestoreDone { repository, yes }),
        (Some(backup), None, false) if !overwrite && !yes => {
            Ok(Request::Restore { repository, backup })
        }
        (None, Some(target), false) if !yes => Ok(Request::Backup {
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
/// Three lines: the backup with its size and the repository, the warning, and the guard.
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
    text.push_str(
        "Work recorded after the backup is gone from the repository, and each checkout keeps its files. gos v status shows a file changed after the backup as E, and a deleted file as !\n",
    );
    text.push_str(&format!(
        "The restore went back to the path patterns of the backup, which can be older than the ones you had. A working file that was private may now look like code, and a commit on trunk or a shared branch would make its bytes public. So the restored repository holds a restore guard: Gossil writes nothing public until you check. Run gos v backup --repository {quoted} --restore-done to list the working files that no pattern claims now, keep each private one private, then run it again with --yes to clear the guard\n",
        quoted = shell_quote(&repository.to_string())
    ));
    text.push_str(&format!(
        "Run gos v verify --repository {repository} to prove the history\n"
    ));
    text
}

/// The first line of the check of a restore, by the cause of the guard.
/// # Arguments
/// * `cause` - The cause, from [`crate::storage::guard_cause`].
/// # Returns
/// What happened, in plain words.
pub(crate) fn guard_story(cause: &str) -> &'static str {
    if cause == "open" {
        "gos v open bound a folder that already held working files to this repository, whose list of path patterns may not have been written with those working files in view"
    } else if cause == "backup" {
        "this SQLite file is a copy that gos v backup made, and its list of path patterns may be older than the working files"
    } else {
        "a restore went back to an older copy of this repository, and so to an older list of path patterns"
    }
}

/// The note that each command prints while the restore guard stands.
/// # Arguments
/// * `cause` - The cause, from [`crate::storage::guard_cause`].
/// * `repository` - The repository file.
/// # Returns
/// The note, which says what happened and names the command that lists the working files.
pub(crate) fn guard_note(cause: &str, repository: &std::path::Path) -> String {
    format!(
        "NOTE: {}. A working file that was private may now look like code. Until you check, Gossil writes nothing public. Run gos v backup --repository {} --restore-done to list the working files to check.",
        guard_story(cause),
        shell_quote(&repository.display().to_string())
    )
}

/// Give the text of the check of a restore.
/// # Arguments
/// * `check` - What the check read.
/// * `repository` - The repository file.
/// * `cleared` - `None` without `--yes`, else whether the guard was cleared.
/// # Returns
/// What happened, each working copy with each working file to check and the command
/// that keeps it private, and the state of the guard.
fn checked(check: &RestoreCheck, repository: &std::path::Path, cleared: Option<bool>) -> String {
    let repo = shell_quote(&repository.display().to_string());
    let Some(token) = &check.guard else {
        return "This repository holds no restore guard, so there is nothing to clear\n".into();
    };
    let mut text = format!(
        "This repository holds a restore guard: {}. A working file that was private may now look like code, and a commit on trunk or a shared branch would make its bytes public. Until the guard is cleared, Gossil writes nothing public.\n",
        guard_story(crate::storage::guard_cause(token))
    );
    // Only a pattern of a compartment that exists keeps a working file private, so the
    // commands name `agent` when it exists, else the first compartment. With no
    // compartment they name `agent`, which `gos i init` makes, and a note below says to
    // run it.
    let keep = |root: &str, path: &str| {
        let pattern = shell_quote(&glob_literal(path));
        let name = check
            .compartments
            .iter()
            .find(|name| name.as_str() == "agent")
            .or(check.compartments.first())
            .map_or("agent".to_owned(), |name| shell_quote(name));
        format!("cd {root} && gos v compartment edit {name} --add-path {pattern}")
    };
    let mut count = 0usize;
    for copy in &check.working_copies {
        let root = shell_quote(&copy.root);
        match &copy.files {
            WorkingCopyFiles::Unreachable(reason) => text.push_str(&format!(
                "Working copy {} at {root}: Gossil cannot read its folder ({reason}). Check its working files by hand before you clear the guard\n",
                copy.checkout_id
            )),
            WorkingCopyFiles::GitWorktree => text.push_str(&format!(
                "Working copy {} at {root}: Git holds its code, so gos v add there takes only the paths of the compartments, and gos v commit records no code\n",
                copy.checkout_id
            )),
            WorkingCopyFiles::Files(files) if files.is_empty() => text.push_str(&format!(
                "Working copy {} at {root}: each working file is claimed by a pattern or recorded as code\n",
                copy.checkout_id
            )),
            WorkingCopyFiles::Files(files) => {
                text.push_str(&format!(
                    "Working copy {} at {root}: these working files are claimed by no pattern, and the working copy does not record them as code. If one was private, keep it private:\n",
                    copy.checkout_id
                ));
                for file in files {
                    count += 1;
                    let path = shell_quote(&file.path);
                    text.push_str(&match file.kind {
                        UnclaimedKind::Untracked => format!(
                            "  {path}, not tracked: {}\n",
                            keep(&root, &file.path)
                        ),
                        UnclaimedKind::PendingAdd => format!(
                            "  {path}, a pending add of the code: cd {root} && gos v rm --path {path}, then {}\n",
                            keep(&root, &file.path)
                        ),
                        UnclaimedKind::Removed => format!(
                            "  {path}, marked by gos v rm: do not gos v add it again. After you clear the guard, the next commit of the code records its removal; then {}\n",
                            keep(&root, &file.path)
                        ),
                    });
                }
            }
        }
    }
    if count > 0 && check.compartments.is_empty() {
        text.push_str("This repository has no compartment yet, so run gos i init first in one of these working copies: it makes the compartment agent that the commands above name\n");
    }
    text.push_str(&format!(
        "Working files to check: {count}. A working file of the code that changed after the backup, or that came from a private branch after it, is not in the list: gos v status shows it as E, so check that it holds no private bytes before a public commit. A working copy that is not registered, such as one that the restore named as not in the backup, is not checked: open it again with gos v open first\n"
    ));
    text.push_str(&match cleared {
        None => format!(
            "The guard stands. When each working file above is right, run gos v backup --repository {repo} --restore-done --yes to clear it\n"
        ),
        Some(true) => "Cleared the restore guard. Gossil writes public check-ins, branches and tags again\n".into(),
        Some(false) => format!(
            "The guard stands: a restore wrote it again during the check. Run gos v backup --repository {repo} --restore-done again\n"
        ),
    });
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
                // The restore says what its guard means, so the wipe prints no note of it.
                tokio::runtime::Builder::new_current_thread()
                    .build()?
                    .block_on(async {
                        let mut owner = crate::storage::LocalOwnerRepository::open(
                            &repository,
                            crate::vcs_open::limits(),
                        )
                        .await?;
                        crate::vcs_open::unwiped(&mut owner, crate::vcs_open::Access::Write).await
                    })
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
        Request::RestoreDone { repository, yes } => {
            let full = std::fs::canonicalize(&repository).unwrap_or(repository.clone());
            let (check, cleared) = block_on(|| {
                let repository = repository.clone();
                async move {
                    // The command that clears the guard prints no note of it. Without
                    // `--yes` it only reads, so it runs on a SQLite file that the user may
                    // only read.
                    let (mut owner, access) = if yes {
                        (
                            crate::storage::LocalOwnerRepository::open(
                                &repository,
                                crate::vcs_open::limits(),
                            )
                            .await?,
                            crate::vcs_open::Access::Write,
                        )
                    } else {
                        (
                            crate::storage::LocalOwnerRepository::open_read_only(
                                &repository,
                                crate::vcs_open::limits(),
                            )
                            .await?,
                            crate::vcs_open::Access::Read,
                        )
                    };
                    crate::vcs_open::unwiped(&mut owner, access).await?;
                    let check = owner
                        .restore_check(
                            crate::vcs_open::limits(),
                            crate::vcs_open::tracking_limits(),
                        )
                        .await?;
                    let cleared = match (&check.guard, yes) {
                        (Some(token), true) => Some(
                            owner
                                .clear_restore_guard(token, crate::vcs_open::limits())
                                .await?,
                        ),
                        _ => None,
                    };
                    Ok((check, cleared))
                }
            })?;
            // A restore that wrote the guard again during the check keeps it, and the
            // command fails after the text that says so.
            let text = checked(&check, &full, cleared);
            std::io::stdout().lock().write_all(text.as_bytes())?;
            (cleared != Some(false))
                .then(String::new)
                .ok_or("a restore wrote the guard again during the check")?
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
        assert_eq!(
            request(&os(&["--restore-done", "--repository", "r"])),
            Ok(Request::RestoreDone {
                repository: "r".into(),
                yes: false
            })
        );
        assert_eq!(
            request(&os(&["--yes", "--repository", "r", "--restore-done"])),
            Ok(Request::RestoreDone {
                repository: "r".into(),
                yes: true
            })
        );
        for refused in [
            &[][..],
            &["--repository", "r", "--yes"],
            &["--repository", "r", "--yes", "b"],
            &["--repository", "r", "--restore", "b", "--yes"],
            &["--repository", "r", "--restore-done", "b"],
            &["--repository", "r", "--restore-done", "--overwrite"],
            &["--repository", "r", "--restore-done", "--restore", "b"],
            &["--repository", "r", "--restore-done", "--restore-done"],
            &["--repository", "r", "--restore-done", "--yes", "--yes"],
            &["--restore-done"],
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

    /// The check of a restore names each working file with the command that keeps it
    /// private, each working copy that it cannot read, and the state of the guard.
    /// # Panics
    /// Panics if a line differs.
    #[test]
    fn the_check_names_each_working_file_and_the_state_of_the_guard() {
        use crate::storage::{UnclaimedFile, WorkingCopyCheck};
        let repo = std::path::Path::new("/r/repo.gossil");
        let none = RestoreCheck {
            guard: None,
            compartments: Vec::new(),
            working_copies: Vec::new(),
        };
        assert_eq!(
            checked(&none, repo, None),
            "This repository holds no restore guard, so there is nothing to clear\n"
        );
        let file = |path: &str, kind| UnclaimedFile {
            path: path.into(),
            kind,
        };
        let mut check = RestoreCheck {
            // The token of the text `restore 2026-12-12 10:00:00 ab`.
            guard: Some(format!(
                "text:{}",
                crate::content_hash::hex(b"restore 2026-12-12 10:00:00 ab")
            )),
            compartments: vec!["docs".into()],
            working_copies: vec![
                WorkingCopyCheck {
                    checkout_id: "work".into(),
                    root: "/w".into(),
                    files: WorkingCopyFiles::Files(vec![
                        file("a b", UnclaimedKind::Untracked),
                        file("c*", UnclaimedKind::PendingAdd),
                        file("d", UnclaimedKind::Removed),
                    ]),
                },
                WorkingCopyCheck {
                    checkout_id: "gone".into(),
                    root: "/g".into(),
                    files: WorkingCopyFiles::Unreachable("no folder".into()),
                },
                WorkingCopyCheck {
                    checkout_id: "git".into(),
                    root: "/t".into(),
                    files: WorkingCopyFiles::GitWorktree,
                },
                WorkingCopyCheck {
                    checkout_id: "clean".into(),
                    root: "/c".into(),
                    files: WorkingCopyFiles::Files(Vec::new()),
                },
            ],
        };
        let text = checked(&check, repo, None);
        for line in [
            "This repository holds a restore guard: a restore went back to an older copy of this repository, and so to an older list of path patterns. ",
            "  'a b', not tracked: cd '/w' && gos v compartment edit 'docs' --add-path 'a b'\n",
            "  'c*', a pending add of the code: cd '/w' && gos v rm --path 'c*', then cd '/w' && gos v compartment edit 'docs' --add-path 'c[*]'\n",
            "  'd', marked by gos v rm: do not gos v add it again. After you clear the guard, the next commit of the code records its removal; then cd '/w' && gos v compartment edit 'docs' --add-path 'd'\n",
            "Working copy gone at '/g': Gossil cannot read its folder (no folder). Check its working files by hand before you clear the guard\n",
            "Working copy git at '/t': Git holds its code",
            "Working copy clean at '/c': each working file is claimed by a pattern or recorded as code\n",
            "Working files to check: 3. ",
            "The guard stands. When each working file above is right, run gos v backup --repository '/r/repo.gossil' --restore-done --yes to clear it\n",
        ] {
            assert!(text.contains(line), "{line}\n{text}");
        }
        // The compartment agent is named first, and with no compartment, gos i init makes it.
        check.compartments = vec!["a".into(), "agent".into()];
        assert!(checked(&check, repo, Some(true)).contains("edit 'agent' --add-path 'a b'"));
        check.compartments.clear();
        let text = checked(&check, repo, Some(true));
        assert!(text.contains("cd '/w' && gos v compartment edit agent --add-path 'a b'\n"));
        assert!(text.contains("no compartment yet, so run gos i init first"));
        assert!(text.ends_with(
            "Cleared the restore guard. Gossil writes public check-ins, branches and tags again\n"
        ));
        assert!(
            checked(&check, repo, Some(false))
                .contains("a restore wrote it again during the check")
        );
        // A guard that a bind of gos v open wrote says so.
        check.guard = Some(format!(
            "text:{}",
            crate::content_hash::hex(b"open 2026-12-12 10:00:00 ab")
        ));
        assert!(
            checked(&check, repo, None).starts_with(
                "This repository holds a restore guard: gos v open bound a folder that already held working files"
            )
        );
        assert!(
            guard_note("open", repo)
                .starts_with("NOTE: gos v open bound a folder that already held working files")
        );
        assert!(
            guard_note("restore", repo).contains("--repository '/r/repo.gossil' --restore-done")
        );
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
