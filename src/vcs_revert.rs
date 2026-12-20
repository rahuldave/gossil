//! Adapt `revert`, `undo` and `redo`.
//!
//! `revert` drops the edits of a checkout, or of the named paths, and prints Fossil's
//! `REVERT` and `UNMANAGE` lines. `undo` takes the last revert or update back, and
//! `redo` takes the last undo back. They print Fossil's `UNDO`, `REDO`, `NEW` and
//! `DELETE` lines. A Fossil flag that this build lacks exits 69 and names the flag.
//!
//! ## Recommendations
//! Keep the output in path order, as Fossil prints it, so that the oracle compares
//! the lines one for one.
use crate::storage::{
    RevertOutcome, RevertRequest, TrackingLimits, UndoAction, UndoDirection, UndoOutcome,
    UndoRequest,
};
use std::{ffi::OsString, io::Write, path::PathBuf};

/// Preserve grammar, admission, storage and output failures.
type Error = Box<dyn std::error::Error>;

/// The line that Fossil prints after a command that undo can take back.
pub(crate) const UNDO_NOTE: &str =
    " \"gos v undo\" is available to undo changes to the working checkout.\n";

/// Give the command line that `undo -n` prints, which is the command and its
/// arguments, as Fossil's `undo_cmdline` holds them.
/// # Arguments
/// * `command` - The command name.
/// * `args` - The arguments after the command name.
/// # Returns
/// The words joined by spaces. An argument that is not UTF-8 is written lossily.
pub(crate) fn command_line(command: &str, args: &[OsString]) -> String {
    std::iter::once(command.to_owned())
        .chain(args.iter().map(|arg| arg.to_string_lossy().into_owned()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The parsed command line of `revert`, `undo` or `redo`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Options {
    /// The repository path.
    repository: PathBuf,
    /// The checkout identity.
    checkout: String,
    /// The `--path` values of `revert`.
    paths: Vec<String>,
    /// The `-r` version of `revert`.
    revision: Option<String>,
    /// `-n`/`--dry-run` of `undo` and `redo`.
    dry_run: bool,
    /// The value of `--compartment`, or `None` for every part.
    compartment: Option<String>,
}

/// Refuse a flag that this build lacks, with status 69.
/// # Arguments
/// * `command` - The command name.
/// * `flag` - The flag.
/// # Returns
/// The refusal.
fn unsupported(command: &str, flag: &str) -> Error {
    Box::new(crate::storage::Unsupported(format!(
        "gossil: {command} does not support {flag} in this build"
    )))
}

/// Parse the arguments of `revert`, or of `undo` and `redo`.
/// # Arguments
/// * `args` - The arguments after the command name.
/// * `command` - `revert`, `undo` or `redo`.
/// * `limits` - The path ceilings.
/// # Returns
/// The options.
/// # Errors
/// Refuses an unsupported Fossil flag (as [`crate::storage::Unsupported`]), an
/// unknown or repeated option, a missing value and too many paths.
fn options(args: &[OsString], command: &str, limits: TrackingLimits) -> Result<Options, Error> {
    let revert = command == "revert";
    let usage = if revert {
        "Usage: gos v revert [--repository REPO] [--checkout ID] [--path PATH ...] [-r VERSION] [--compartment NAME]"
    } else {
        "Usage: gos v undo|redo [--repository REPO] [--checkout ID] [-n|--dry-run] [--compartment NAME]"
    };
    let (mut repository, mut checkout, mut revision) = (None, None, None);
    let (mut paths, mut dry_run, mut compartment) = (Vec::new(), false, None);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if let Some(name) =
            crate::vcs_open::compartment_option(command, arg, &mut args, compartment.is_some())
        {
            compartment = Some(name?);
            continue;
        }
        let text = arg.to_str().ok_or("revert arguments must be UTF-8")?;
        match text {
            "--noundo" if revert => return Err(unsupported(command, text)),
            "--path" if !revert => return Err(unsupported(command, "FILES")),
            "--repository" if repository.is_none() => {
                repository = Some(PathBuf::from(
                    args.next().ok_or("--repository requires REPO")?,
                ));
            }
            "--checkout" if checkout.is_none() => {
                let value = args
                    .next()
                    .ok_or("--checkout requires ID")?
                    .to_str()
                    .ok_or("checkout ID must be UTF-8")?;
                if value.is_empty() || value.len() > 1024 || value.contains('\0') {
                    return Err("checkout identity limit or spelling".into());
                }
                checkout = Some(value.to_owned());
            }
            "--path" => {
                let value = args
                    .next()
                    .ok_or("--path requires PATH")?
                    .to_str()
                    .ok_or("tracking path must be UTF-8")?;
                if value.len() > limits.path_bytes {
                    return Err("tracking path limit".into());
                }
                if paths.len() >= limits.paths {
                    return Err(crate::vcs_tracking::too_many_paths(command, limits.paths).into());
                }
                paths.push(value.to_owned());
            }
            "-r" | "--revision" if revert && revision.is_none() => {
                let value = args
                    .next()
                    .ok_or("-r requires VERSION")?
                    .to_str()
                    .ok_or("version must be UTF-8")?;
                revision = Some(value.to_owned());
            }
            "-n" | "--dry-run" | "--explain" if !revert && !dry_run => dry_run = true,
            _ => return Err(usage.into()),
        }
    }
    let (repository, checkout) = crate::vcs_open::infer_selection(repository, checkout)?;
    // Each path is relative to the current folder, as in Fossil and Git.
    let paths = crate::vcs_open::tree_paths(paths)?;
    Ok(Options {
        repository,
        checkout,
        paths,
        revision,
        dry_run,
        compartment,
    })
}

/// Render the output of `revert` as Fossil prints it.
/// # Arguments
/// * `outcome` - The result.
/// # Returns
/// The text, with the line about undo when the revert saved a state.
fn revert_text(outcome: &RevertOutcome) -> String {
    let mut out: String = outcome
        .changes
        .iter()
        .map(|line| {
            let path = line.purged.as_deref().unwrap_or(&line.path);
            format!("{:<8} {path}\n", line.action.word())
        })
        .collect();
    if outcome.saved
        && outcome
            .changes
            .iter()
            .any(|line| line.action == crate::storage::RevertAction::Revert)
    {
        out.push_str(UNDO_NOTE);
    }
    out
}

/// Render the output of `undo` or `redo` as Fossil prints it.
/// # Arguments
/// * `outcome` - The result.
/// * `direction` - The command.
/// * `dry_run` - Whether it was a dry run.
/// # Returns
/// The text.
fn undo_text(outcome: &UndoOutcome, direction: UndoDirection, dry_run: bool) -> String {
    let mut out = String::new();
    if dry_run {
        let Some(available) = outcome.available else {
            return "No undo or redo is available\n".to_owned();
        };
        let (article, name) = match available {
            UndoDirection::Undo => ("An", "undo"),
            UndoDirection::Redo => ("A", "redo"),
        };
        out.push_str(&format!(
            "{article} {name} is available for the following command:\n\n   gos v {}\n\n",
            outcome.command
        ));
        if outcome.changes.is_empty() {
            out.push_str("No file changes would occur with this undo/redo.\n");
            return out;
        }
        out.push_str(&format!(
            "The following file changes would occur if the command above is {name}ne:\n\n"
        ));
        for line in &outcome.changes {
            let word = if line.action == UndoAction::Delete {
                "DELETE"
            } else {
                "UPDATE"
            };
            out.push_str(&format!("{word} {}\n", line.path));
        }
        return out;
    }
    for line in &outcome.changes {
        let word = match (line.action, direction) {
            (UndoAction::Swap, UndoDirection::Undo) => "UNDO  ",
            (UndoAction::Swap, UndoDirection::Redo) => "REDO  ",
            (UndoAction::New, _) => "NEW   ",
            (UndoAction::Delete, _) => "DELETE",
        };
        out.push_str(&format!("{word} {}\n", line.path));
    }
    if let Some(moved) = &outcome.moved {
        out.push_str("--------------------\n");
        out.push_str(&format!(
            "{:<13} {} {}\n",
            "updated-to:",
            &moved.hash[..moved.hash.len().min(40)],
            moved.date
        ));
    }
    out
}

/// Run the attempts of one command, with one retry after a locked database.
/// # Arguments
/// * `attempt` - One attempt.
/// # Returns
/// The outcome.
/// # Errors
/// Gives the refusal of the last attempt.
fn block_on<T, F, Fut>(attempt: F) -> Result<T, Error>
where
    F: Fn() -> Fut,
    Fut: std::future::Future<Output = Result<T, Error>>,
{
    tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(crate::vcs_open::retry_locked(attempt, |error: &Error| {
            crate::vcs_open::is_locked(&**error)
        }))
}

/// Run `revert`.
/// # Arguments
/// * `args` - The arguments after the command name.
/// # Returns
/// Success after the output.
/// # Errors
/// Gives the refusals of the parser and of the engine, and output failures.
/// # Panics
/// Panics if called from an already running Tokio runtime.
pub(crate) fn revert(args: &[OsString]) -> Result<(), Error> {
    let tracking = crate::vcs_open::tracking_limits();
    let options = options(args, "revert", tracking)?;
    let command = command_line("revert", args);
    // A retry after the plan is stored finishes it, prints the planned outcome and
    // reverts nothing more.
    let planned = std::sync::Mutex::new(None::<RevertOutcome>);
    let attempt = || {
        let options = options.clone();
        let (planned, command) = (&planned, &command);
        async move {
            // The open finishes a stored plan that a locked database stopped, and the
            // engine then gives that plan.
            let (mut owner, view) =
                crate::vcs_open::admit_existing(options.repository, options.checkout).await?;
            owner
                .revert_checkout(
                    &view.checkout_id,
                    RevertRequest {
                        expected: &view,
                        paths: &options.paths,
                        revision: options.revision.as_deref(),
                        compartment: options.compartment.as_deref(),
                        command,
                        planned,
                    },
                    crate::vcs_open::limits(),
                    tracking,
                )
                .await
                .map_err(Error::from)
        }
    };
    let outcome = block_on(attempt)?;
    std::io::stdout()
        .lock()
        .write_all(revert_text(&outcome).as_bytes())?;
    Ok(())
}

/// Run `undo` or `redo`.
/// # Arguments
/// * `args` - The arguments after the command name.
/// * `direction` - The command.
/// # Returns
/// Success after the output.
/// # Errors
/// Gives the refusals of the parser and of the engine, and output failures.
/// # Panics
/// Panics if called from an already running Tokio runtime.
pub(crate) fn undo(args: &[OsString], direction: UndoDirection) -> Result<(), Error> {
    let options = options(args, direction.name(), crate::vcs_open::tracking_limits())?;
    // A retry after the plan is stored finishes it, prints the planned outcome and
    // swaps nothing more.
    let planned = std::sync::Mutex::new(None::<UndoOutcome>);
    let attempt = || {
        let options = options.clone();
        let planned = &planned;
        async move {
            // The open finishes a stored plan that a locked database stopped, and the
            // engine then gives that plan.
            let (mut owner, view) = if options.dry_run {
                crate::vcs_open::admit_existing_dry(options.repository, options.checkout).await?
            } else {
                crate::vcs_open::admit_existing(options.repository, options.checkout).await?
            };
            owner
                .undo_checkout(
                    &view.checkout_id,
                    UndoRequest {
                        expected: &view,
                        direction,
                        dry_run: options.dry_run,
                        compartment: options.compartment.as_deref(),
                        planned,
                    },
                    crate::vcs_open::limits(),
                    crate::vcs_open::tracking_limits(),
                )
                .await
                .map_err(Error::from)
        }
    };
    let outcome = block_on(attempt)?;
    std::io::stdout()
        .lock()
        .write_all(undo_text(&outcome, direction, options.dry_run).as_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    //! Check the grammar and the output without a repository.
    use super::*;
    use crate::storage::{CheckoutView, RevertAction, RevertLine, UndoLine, VersionStamp};

    /// Turn string slices into arguments.
    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    /// The parser takes the flags of each command, refuses the Fossil flags that this
    /// build lacks with status 69, and refuses the rest with status 1.
    #[test]
    fn flags_parse_or_name_what_is_unsupported() {
        let limits = crate::vcs_open::tracking_limits();
        let base = ["--repository", "r", "--checkout", "c"];
        let with = |extra: &[&str]| {
            let mut all = base.to_vec();
            all.extend_from_slice(extra);
            args(&all)
        };
        let parsed = options(
            &with(&["--path", "a", "--path", "d", "--revision", "v1"]),
            "revert",
            limits,
        )
        .unwrap();
        assert_eq!(parsed.paths, ["a", "d"]);
        assert_eq!(parsed.revision.as_deref(), Some("v1"));
        assert!(options(&with(&["-n"]), "undo", limits).unwrap().dry_run);
        assert!(
            options(&with(&["--explain"]), "redo", limits)
                .unwrap()
                .dry_run
        );
        for (extra, command) in [
            (&["--noundo"][..], "revert"),
            (&["--path", "a"][..], "undo"),
            (&["--path", "a"][..], "redo"),
        ] {
            let error = options(&with(extra), command, limits).unwrap_err();
            assert!(crate::storage::unsupported(&*error), "{extra:?}");
        }
        for (extra, command) in [
            (&["-n"][..], "revert"),
            (&["-r", "a", "-r", "b"][..], "revert"),
            (&["-r"][..], "revert"),
            (&["--path"][..], "revert"),
            (&["-n", "-n"][..], "undo"),
            (&["-r", "a"][..], "undo"),
            (&["file"][..], "redo"),
        ] {
            let error = options(&with(extra), command, limits).unwrap_err();
            assert!(!crate::storage::unsupported(&*error), "{extra:?}");
        }
        assert!(options(&args(&["--checkout", "c"]), "undo", limits).is_err());
        assert!(options(&args(&["--repository", "r"]), "undo", limits).is_err());
        let empty = options(
            &args(&["--repository", "r", "--checkout", ""]),
            "undo",
            limits,
        );
        assert!(empty.unwrap_err().to_string().contains("checkout identity"));
        let long = "x".repeat(limits.path_bytes + 1);
        assert!(options(&with(&["--path", &long]), "revert", limits).is_err());
        let two = TrackingLimits { paths: 2, ..limits };
        assert!(options(&with(&["--path", "a", "--path", "b"]), "revert", two).is_ok());
        let error = options(
            &with(&["--path", "a", "--path", "b", "--path", "c"]),
            "revert",
            two,
        );
        assert!(error.is_err());
        assert_eq!(
            command_line("revert", &args(&["--path", "a b"])),
            "revert --path a b"
        );
    }

    /// The output follows Fossil's revert, undo and redo lines.
    #[test]
    fn output_follows_fossil() {
        let view = CheckoutView {
            repository_id: "r".into(),
            checkout_id: "c".into(),
            registered_root: PathBuf::from("/x"),
            head: "s".into(),
            generation: 0,
            pending_version: 0,
        };
        let mut revert = RevertOutcome {
            changes: vec![
                RevertLine {
                    path: "a".into(),
                    action: RevertAction::Revert,
                    purged: None,
                },
                RevertLine {
                    path: "b".into(),
                    action: RevertAction::Unmanage,
                    purged: None,
                },
                RevertLine {
                    path: "c".into(),
                    action: RevertAction::Kept,
                    purged: Some("c: purged on 2026-12-20 10:00:00".into()),
                },
            ],
            saved: true,
            view: view.clone(),
        };
        assert_eq!(
            revert_text(&revert),
            format!(
                "REVERT   a\nUNMANAGE b\nKEPT     c: purged on 2026-12-20 10:00:00\n{UNDO_NOTE}"
            )
        );
        revert.changes.remove(0);
        assert_eq!(
            revert_text(&revert),
            "UNMANAGE b\nKEPT     c: purged on 2026-12-20 10:00:00\n"
        );
        let mut undo = UndoOutcome {
            available: Some(UndoDirection::Undo),
            command: "revert".into(),
            changes: vec![
                UndoLine {
                    path: "a".into(),
                    action: UndoAction::Swap,
                },
                UndoLine {
                    path: "b".into(),
                    action: UndoAction::New,
                },
                UndoLine {
                    path: "c".into(),
                    action: UndoAction::Delete,
                },
            ],
            moved: None,
            view,
        };
        assert_eq!(
            undo_text(&undo, UndoDirection::Undo, false),
            "UNDO   a\nNEW    b\nDELETE c\n"
        );
        assert!(undo_text(&undo, UndoDirection::Redo, false).starts_with("REDO   a\n"));
        assert_eq!(
            undo_text(&undo, UndoDirection::Redo, true),
            "An undo is available for the following command:\n\n   gos v revert\n\nThe following file changes would occur if the command above is undone:\n\nUPDATE a\nUPDATE b\nDELETE c\n"
        );
        undo.moved = Some(VersionStamp {
            hash: "a".repeat(64),
            date: "2026-11-20 00:00:01 UTC".into(),
        });
        assert!(
            undo_text(&undo, UndoDirection::Undo, false).ends_with(&format!(
                "--------------------\nupdated-to:   {} 2026-11-20 00:00:01 UTC\n",
                "a".repeat(40)
            ))
        );
        undo.available = Some(UndoDirection::Redo);
        undo.changes.clear();
        assert_eq!(
            undo_text(&undo, UndoDirection::Undo, true),
            "A redo is available for the following command:\n\n   gos v revert\n\nNo file changes would occur with this undo/redo.\n"
        );
        undo.available = None;
        assert_eq!(
            undo_text(&undo, UndoDirection::Undo, true),
            "No undo or redo is available\n"
        );
    }
}
