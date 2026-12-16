//! Adapt `update` and `checkout`, which move a clean checkout to a version.
//!
//! Both commands read the repository and the checkout from the locator of the
//! current folder, as the other `vcs` commands do. They print the lines of Fossil. `update` prints `ADD`,
//! `UPDATE` and `REMOVE` lines and a summary, and `checkout` prints each path of the
//! version. A Fossil flag that this build lacks exits 69 and names the flag.
//!
//! ## Recommendations
//! Keep the output in path order, as Fossil prints it, so that the oracle compares
//! the lines one for one.
use crate::storage::{FileAction, MaterializeKind, UndoNote, UpdateOutcome, UpdateRequest};
use std::{ffi::OsString, io::Write, path::PathBuf};

/// Preserve grammar, admission, storage and output failures.
type Error = Box<dyn std::error::Error>;

/// The flags of `fossil update` that this build refuses with status 69.
const UPDATE_REFUSED: &[&str] = &[
    "--setmtime",
    "-K",
    "--keep-merge-files",
    "--debug",
    "--force-missing",
    "-W",
    "--width",
    "--case-sensitive",
    "-B",
    "--proxy",
];

/// The flags of `fossil checkout` that this build refuses with status 69.
const CHECKOUT_REFUSED: &[&str] = &[
    "-f",
    "--force",
    "-k",
    "--keep",
    "--prompt",
    "--setmtime",
    "--force-missing",
];

/// The parsed command line.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Options {
    /// The repository path.
    repository: PathBuf,
    /// The checkout identity.
    checkout: String,
    /// The version name, or `None` for the tip.
    version: Option<String>,
    /// `-n`/`--dry-run`.
    dry_run: bool,
    /// `-v`/`--verbose`.
    verbose: bool,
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

/// Parse the arguments of `update` or `checkout`.
/// # Arguments
/// * `args` - The arguments after the command name.
/// * `kind` - The command.
/// # Returns
/// The options.
/// # Errors
/// Refuses an unsupported Fossil flag (as [`crate::storage::Unsupported`]), an
/// unknown or repeated option, a missing value, a second version, and a version
/// beside `--latest`.
fn options(args: &[OsString], kind: MaterializeKind) -> Result<Options, Error> {
    let (command, refused) = match kind {
        MaterializeKind::Update | MaterializeKind::Open => ("update", UPDATE_REFUSED),
        MaterializeKind::Checkout => ("checkout", CHECKOUT_REFUSED),
    };
    let (mut repository, mut checkout, mut version) = (None, None, None);
    let (mut dry_run, mut verbose, mut latest, mut nosync) = (false, false, false, false);
    let mut compartment = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if let Some(name) =
            crate::vcs_open::compartment_option(command, arg, &mut args, compartment.is_some())
        {
            compartment = Some(name?);
            continue;
        }
        let text = arg.to_str().ok_or("update arguments must be UTF-8")?;
        if refused.contains(&text) {
            return Err(unsupported(command, text));
        }
        match text {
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
            "-n" | "--dry-run" if kind == MaterializeKind::Update && !dry_run => dry_run = true,
            "-v" | "--verbose" if kind == MaterializeKind::Update && !verbose => verbose = true,
            "--nosync" if kind == MaterializeKind::Update && !nosync => nosync = true,
            "--latest" if !latest => latest = true,
            _ if !text.starts_with('-') && version.is_none() => version = Some(text.to_owned()),
            _ if !text.starts_with('-') && kind == MaterializeKind::Update => {
                // Fossil's update takes files after the version.
                return Err(unsupported(command, "FILES"));
            }
            _ => return Err(format!("unknown or duplicate {command} option {text}").into()),
        }
    }
    if latest && version.is_some() {
        return Err(format!("{command} takes VERSION or --latest, not both").into());
    }
    if kind == MaterializeKind::Checkout && !latest && version.is_none() {
        return Err("checkout requires VERSION or --latest".into());
    }
    // `--latest` names the tip, the newest check-in of the repository, as in Fossil.
    if latest {
        version = Some("tip".to_owned());
    }
    let (repository, checkout) = crate::vcs_open::infer_selection(repository, checkout)?;
    Ok(Options {
        repository,
        checkout,
        version,
        dry_run,
        verbose,
        compartment,
    })
}

/// Give the first 40 digits of a hash, as Fossil's `%.40s` prints it.
/// # Arguments
/// * `hash` - The hash.
/// # Returns
/// At most 40 characters.
fn short(hash: &str) -> &str {
    &hash[..hash.len().min(40)]
}

/// Render the output of `update` as Fossil prints it on standard output.
/// # Arguments
/// * `outcome` - The result.
/// * `verbose` - Whether to print `UNCHANGED` lines.
/// # Returns
/// The text, with a final newline.
pub(crate) fn update_text(outcome: &UpdateOutcome, verbose: bool) -> String {
    let mut out = String::new();
    for change in &outcome.changes {
        if change.action != FileAction::Unchanged || verbose {
            out.push_str(&format!("{} {}\n", change.action.word(), change.path));
        }
    }
    out.push_str(&"-".repeat(79));
    out.push('\n');
    if outcome.modified == 0 {
        out.push_str(&format!(
            "{:<13} {} {}\n{:<13} None. Already up-to-date.\n",
            "checkout:",
            short(&outcome.to.hash),
            outcome.to.date,
            "changes:"
        ));
    } else {
        out.push_str(&format!(
            "{:<13} {} {}\n{:<13} {} {}\n{:<13} {} file{} modified.\n",
            "updated-from:",
            short(&outcome.from.hash),
            outcome.from.date,
            "updated-to:",
            short(&outcome.to.hash),
            outcome.to.date,
            "changes:",
            outcome.modified,
            if outcome.modified > 1 { "s" } else { "" }
        ));
    }
    // Each compartment that the move brought to its target, or that stays.
    for taken in &outcome.taken {
        match &taken.held {
            // A move to a version with no paired C leaves the compartment with no C.
            None if taken.to.is_empty() => out.push_str(&format!(
                "{:<13} {} at no check-in\n",
                "compartment:", taken.name
            )),
            None => out.push_str(&format!(
                "{:<13} {} at {}\n",
                "compartment:",
                taken.name,
                short(&taken.to)
            )),
            Some(reason) => out.push_str(&format!(
                "{:<13} {} stays at {}: {reason}\n",
                "compartment:",
                taken.name,
                taken.from.as_deref().map_or("no check-in", short)
            )),
        }
    }
    for note in &outcome.notes {
        out.push_str(&format!("NOTE: {note}\n"));
    }
    out
}

/// Render the warning that Fossil prints on standard error after a dry run.
/// # Arguments
/// * `outcome` - The result.
/// # Returns
/// The warning, with a final newline.
fn dry_run_text(outcome: &UpdateOutcome) -> String {
    format!(
        "\nREMINDER: this was a dry run - no files were actually changed (checkout is still {}).\n",
        &outcome.from.hash[..outcome.from.hash.len().min(10)]
    )
}

/// Render the output of `checkout`.
///
/// The output is each path of the version as Fossil prints it, or nothing when the
/// checkout is already at the version. Then it holds one line of output for each
/// compartment that `--compartment NAME` moved.
/// # Arguments
/// * `outcome` - The result.
/// # Returns
/// The text.
fn checkout_text(outcome: &UpdateOutcome) -> String {
    let mut out: String = if outcome.from.hash == outcome.to.hash {
        String::new()
    } else {
        outcome
            .tree
            .iter()
            .map(|path| format!("{path}\n"))
            .collect()
    };
    // `checkout --compartment NAME VERSION` names the C that it moved the compartment to.
    for taken in outcome.taken.iter().filter(|taken| taken.held.is_none()) {
        out.push_str(&format!(
            "{:<13} {} at {}\n",
            "compartment:",
            taken.name,
            short(&taken.to)
        ));
    }
    out
}

/// Render what update says about undo, on standard output and on standard error.
/// # Arguments
/// * `note` - What the update saved.
/// # Returns
/// The text of standard output and the text of standard error.
fn undo_text(note: &UndoNote) -> (&'static str, String) {
    match note {
        UndoNote::Saved => (crate::vcs_revert::UNDO_NOTE, String::new()),
        UndoNote::TooLarge(path) => (
            "",
            format!(
                "gossil: gos v undo cannot take this update back, because {path:?} is larger than one saved row\n"
            ),
        ),
        UndoNote::None => ("", String::new()),
    }
}

/// Choose the version name of one attempt of the command.
///
/// Once a plan is stored, the attempt names the planned version, so that a retry
/// never moves the checkout twice. Before that, it names the version of the
/// command line.
/// # Arguments
/// * `planned` - The full hash that a stored plan wrote, if any.
/// * `given` - The version name of the command line.
/// # Returns
/// The version name of the attempt.
fn retry_version(
    planned: &std::sync::Mutex<Option<String>>,
    given: Option<String>,
) -> Option<String> {
    planned
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
        .or(given)
}

/// Run `update` or `checkout`.
/// # Arguments
/// * `args` - The arguments after the command name.
/// * `kind` - The command.
/// # Returns
/// Success after the output.
/// # Errors
/// Gives the refusals of the parser and of the engine, and output failures.
/// # Panics
/// Panics if called from an already running Tokio runtime.
pub(crate) fn run(args: &[OsString], kind: MaterializeKind) -> Result<(), Error> {
    let options = options(args, kind)?;
    let command = crate::vcs_revert::command_line(
        match kind {
            MaterializeKind::Update | MaterializeKind::Open => "update",
            MaterializeKind::Checkout => "checkout",
        },
        args,
    );
    // A retry after the plan is stored names the planned version, so that `prev` or
    // `next` never moves twice.
    let planned = std::sync::Mutex::new(None::<String>);
    let attempt = || {
        let options = options.clone();
        let planned = &planned;
        let command = &command;
        async move {
            let version = retry_version(planned, options.version);
            let (mut owner, view) = if options.dry_run {
                crate::vcs_open::admit_existing_dry(options.repository, options.checkout).await?
            } else {
                crate::vcs_open::admit_existing(options.repository, options.checkout).await?
            };
            owner
                .update_checkout(
                    &view.checkout_id,
                    UpdateRequest {
                        expected: &view,
                        version: version.as_deref(),
                        kind,
                        dry_run: options.dry_run,
                        command,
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
    let outcome = tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(crate::vcs_open::retry_locked(attempt, |error: &Error| {
            crate::vcs_open::is_locked(&**error)
        }))?;
    let text = match kind {
        MaterializeKind::Update | MaterializeKind::Open => update_text(&outcome, options.verbose),
        MaterializeKind::Checkout => checkout_text(&outcome),
    };
    std::io::stdout().lock().write_all(text.as_bytes())?;
    let (note, warning) = undo_text(&outcome.undo);
    std::io::stdout().lock().write_all(note.as_bytes())?;
    std::io::stderr().lock().write_all(warning.as_bytes())?;
    if options.dry_run {
        std::io::stderr()
            .lock()
            .write_all(dry_run_text(&outcome).as_bytes())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    //! Check the grammar and the output without a repository.
    use super::*;
    use crate::storage::{CheckoutView, FileChange, VersionStamp};

    /// An attempt names the given version until a plan is stored.
    ///
    /// After that, it names the planned version, even when no name was given or the
    /// lock was poisoned.
    #[test]
    fn a_retry_names_the_planned_version() {
        let planned = std::sync::Mutex::new(None);
        assert_eq!(
            retry_version(&planned, Some("prev".into())).as_deref(),
            Some("prev")
        );
        assert_eq!(retry_version(&planned, None), None);
        *planned.lock().unwrap() = Some("abcd".to_owned());
        assert_eq!(
            retry_version(&planned, Some("prev".into())).as_deref(),
            Some("abcd")
        );
        assert_eq!(retry_version(&planned, None).as_deref(), Some("abcd"));
        let poisoned = std::sync::Arc::new(std::sync::Mutex::new(Some("ef01".to_owned())));
        let held = std::sync::Arc::clone(&poisoned);
        let _ = std::thread::spawn(move || {
            let _guard = held.lock().unwrap();
            panic!("poison the lock");
        })
        .join();
        assert!(poisoned.is_poisoned());
        assert_eq!(
            retry_version(&poisoned, Some("next".into())).as_deref(),
            Some("ef01")
        );
    }

    /// Turn string slices into arguments.
    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    /// The parser refuses each Fossil flag that this build lacks, with its name, and
    /// parses the accepted flags.
    #[test]
    fn flags_parse_or_name_what_is_unsupported() {
        let base = ["--repository", "r", "--checkout", "c"];
        let with = |extra: &[&str]| {
            let mut all = base.to_vec();
            all.extend_from_slice(extra);
            args(&all)
        };
        let parsed = options(
            &with(&["-n", "-v", "--nosync", "abcd"]),
            MaterializeKind::Update,
        )
        .unwrap();
        assert_eq!(parsed.version.as_deref(), Some("abcd"));
        assert!(parsed.dry_run && parsed.verbose);
        assert_eq!(
            options(&with(&["--latest"]), MaterializeKind::Update)
                .unwrap()
                .version
                .as_deref(),
            Some("tip")
        );
        for flag in UPDATE_REFUSED {
            let error = options(&with(&[flag]), MaterializeKind::Update).unwrap_err();
            assert!(crate::storage::unsupported(&*error), "{flag}");
            assert!(error.to_string().contains(flag));
        }
        for flag in CHECKOUT_REFUSED {
            let error = options(&with(&["tip", flag]), MaterializeKind::Checkout).unwrap_err();
            assert!(crate::storage::unsupported(&*error), "{flag}");
        }
        let files = options(&with(&["tip", "file.txt"]), MaterializeKind::Update).unwrap_err();
        assert!(crate::storage::unsupported(&*files));
        assert!(files.to_string().contains("FILES"));
        for (extra, kind) in [
            (&["tip", "--latest"][..], MaterializeKind::Update),
            (&[][..], MaterializeKind::Checkout),
            (&["-n", "tip"][..], MaterializeKind::Checkout),
            (&["a", "b"][..], MaterializeKind::Checkout),
            (&["--frob"][..], MaterializeKind::Update),
            (&["-n", "-n"][..], MaterializeKind::Update),
        ] {
            let error = options(&with(extra), kind).unwrap_err();
            assert!(!crate::storage::unsupported(&*error), "{extra:?}");
        }
        assert!(options(&args(&["--checkout", "c"]), MaterializeKind::Update).is_err());
        let empty = options(
            &args(&["--repository", "r", "--checkout", ""]),
            MaterializeKind::Update,
        );
        assert!(empty.unwrap_err().to_string().contains("checkout identity"));
        assert_eq!(
            options(&with(&["--latest"]), MaterializeKind::Checkout)
                .unwrap()
                .version
                .as_deref(),
            Some("tip")
        );
    }

    /// The output follows Fossil's update and checkout lines.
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
        let stamp = |c: char| VersionStamp {
            hash: c.to_string().repeat(64),
            date: "2026-11-20 00:00:01 UTC".into(),
        };
        let mut outcome = UpdateOutcome {
            from: stamp('a'),
            to: stamp('b'),
            changes: vec![
                FileChange {
                    path: "a".into(),
                    action: FileAction::Add,
                },
                FileChange {
                    path: "b".into(),
                    action: FileAction::Unchanged,
                },
                FileChange {
                    path: "c".into(),
                    action: FileAction::Remove,
                },
            ],
            modified: 2,
            tree: vec!["a".into(), "b".into()],
            wrote: true,
            undo: UndoNote::Saved,
            taken: Vec::new(),
            notes: Vec::new(),
            view,
        };
        let text = update_text(&outcome, false);
        assert_eq!(
            text,
            format!(
                "ADD a\nREMOVE c\n{}\nupdated-from: {} 2026-11-20 00:00:01 UTC\nupdated-to:   {} 2026-11-20 00:00:01 UTC\nchanges:      2 files modified.\n",
                "-".repeat(79),
                "a".repeat(40),
                "b".repeat(40)
            )
        );
        assert!(update_text(&outcome, true).contains("UNCHANGED b\n"));
        assert!(dry_run_text(&outcome).ends_with(
            "\nREMINDER: this was a dry run - no files were actually changed (checkout is still aaaaaaaaaa).\n"
        ));
        assert_eq!(checkout_text(&outcome), "a\nb\n");
        assert_eq!(undo_text(&UndoNote::None), ("", String::new()));
        assert_eq!(undo_text(&UndoNote::Saved).0, crate::vcs_revert::UNDO_NOTE);
        assert!(
            undo_text(&UndoNote::TooLarge("a".into()))
                .1
                .contains("\"a\" is larger")
        );
        outcome.modified = 0;
        outcome.changes.clear();
        assert!(update_text(&outcome, false).ends_with(&format!(
            "checkout:     {} 2026-11-20 00:00:01 UTC\nchanges:      None. Already up-to-date.\n",
            "b".repeat(40)
        )));
        outcome.to = stamp('a');
        assert_eq!(checkout_text(&outcome), "");
        // Each compartment that the move took in gets one line after the summary.
        outcome.taken.push(crate::storage::TakenIn {
            compartment: "k".repeat(32),
            name: "agent".into(),
            from: None,
            to: "c".repeat(64),
            changes: Vec::new(),
            held: None,
        });
        assert!(update_text(&outcome, false).ends_with(&format!(
            "None. Already up-to-date.\ncompartment:  agent at {}\n",
            "c".repeat(40)
        )));
    }
}
