//! Adapt `gos v capture --from PATH --as NAME` for the CLI.
//!
//! A capture records a file or a folder from outside the working copy, such as the
//! transcript of an agent session, in a private check-in C on the branch of a
//! compartment, at `.gossil/capture/NAME/`. See
//! [`crate::storage::LocalOwnerRepository::capture_from`] for the rules.
//!
//! `--compartment NAME` names the compartment, and may be left out when the repository
//! has exactly one. The comment is `Capture NAME` without `-m`. The date and the user
//! follow the rules of a commit. A capture that changes nothing exits 1.
//!
//! `gos v capture export` and `gos v capture list`, in the module `export`, read the captures
//! back.
//!
//! ## Recommendations
//! Capture again with the same NAME after the source grows. The new C stores the
//! change on top of the last one.
use crate::storage::{CaptureOutcome, CaptureRequest};
use crate::vcs_open::tracking_limits as limits;
use std::{
    ffi::{OsStr, OsString},
    path::PathBuf,
};

mod export;

/// Preserve underlying grammar, admission, storage and output failures.
type Error = Box<dyn std::error::Error>;

/// The usage lines of capture, of its export and of its list.
pub(crate) const USAGE: &str = "Usage: gossil vcs capture --from PATH --as NAME [--compartment NAME] [-m|--comment TEXT] [--user ACTOR] [--date-override DATE] [--allow-future] [--repository REPO] [--checkout ID]\n       gossil vcs capture export [-r VERSION] --as NAME --to DIR [--compartment NAME] [--repository REPO] [--checkout ID]\n       gossil vcs capture list [--compartment NAME] [--repository REPO] [--checkout ID]";

/// The refusal of a capture that records nothing, which exits 1.
const NO_CHANGE: &str =
    "No changes: each file of --from equals its captured version, so the capture records nothing";

/// Hold the selections of the command line.
#[derive(Clone, Debug)]
struct Options {
    /// The repository, from `--repository` or the locator of the checkout.
    repository: PathBuf,
    /// The checkout, from `--checkout` or the locator of the checkout.
    checkout: String,
    /// `--from PATH`, as given.
    from: PathBuf,
    /// `--as NAME`.
    name: String,
    /// `--compartment NAME`.
    compartment: Option<String>,
    /// `--comment TEXT`, or `Capture NAME`.
    comment: String,
    /// `--user ACTOR`. Without it the capture takes the default user.
    actor: Option<String>,
    /// `--date-override DATE`, as given.
    date: Option<String>,
    /// `--allow-future`.
    allow_future: bool,
}

/// Refuse an option that capture does not take, or that it gives twice.
/// # Arguments
/// * `arg` - The option.
/// # Returns
/// The refusal, which ends with the usage line.
fn unknown(arg: &OsStr) -> Error {
    format!(
        "capture does not take {}, or takes it once\n{USAGE}",
        arg.to_string_lossy()
    )
    .into()
}

/// Parse the command line before any repository observation.
/// # Arguments
/// * `args` - Suffix after the capture verb.
/// # Returns
/// The options.
/// # Errors
/// Refuses a positional argument, an unknown or repeated option, a missing value, a
/// missing `--from` or `--as`, a NAME that a check-in cannot hold, and text that is not
/// UTF-8. The library refuses a comment that does not fit one row.
fn options(args: &[OsString]) -> Result<Options, Error> {
    if args.len() > 32 {
        return Err(format!("capture takes at most 32 arguments\n{USAGE}").into());
    }
    let (mut repository, mut checkout, mut from, mut name) = (None, None, None, None);
    let (mut comment, mut actor, mut date) = (None::<String>, None, None);
    let mut compartment = None;
    let mut allow_future = false;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if !arg.as_encoded_bytes().starts_with(b"-") {
            return Err(format!(
                "capture takes no positional argument, and {} is one; give --from PATH --as NAME\n{USAGE}",
                arg.to_string_lossy()
            )
            .into());
        }
        if let Some(value) =
            crate::vcs_open::compartment_option("capture", arg, &mut args, compartment.is_some())
        {
            compartment = Some(value?);
            continue;
        }
        if arg == "--allow-future" && !allow_future {
            allow_future = true;
            continue;
        }
        let arg: &OsStr = if arg == "-m" {
            OsStr::new("--comment")
        } else {
            arg
        };
        if !matches!(
            arg.to_str(),
            Some(
                "--repository"
                    | "--checkout"
                    | "--from"
                    | "--as"
                    | "--comment"
                    | "--user"
                    | "--date-override"
            )
        ) {
            return Err(unknown(arg));
        }
        let value = args
            .next()
            .ok_or_else(|| format!("{} requires a value\n{USAGE}", arg.to_string_lossy()))?;
        if arg == "--from" && from.is_none() {
            if value.is_empty() {
                return Err("capture --from names no path".into());
            }
            from = Some(PathBuf::from(value));
            continue;
        }
        if arg == "--repository" && repository.is_none() {
            repository = Some(PathBuf::from(value));
            continue;
        }
        let text = value
            .to_str()
            .ok_or_else(|| format!("{} must be UTF-8", arg.to_string_lossy()))?;
        if arg == "--as" && name.is_none() {
            crate::storage::check_capture_name(text)?;
            name = Some(text.to_owned());
        } else if arg == "--checkout" && checkout.is_none() {
            if text.is_empty() || text.len() > 1024 {
                return Err("checkout identity limit or spelling".into());
            }
            checkout = Some(text.to_owned());
        } else if arg == "--comment" && comment.is_none() {
            if text.is_empty() {
                return Err("the comment is empty; give -m TEXT, or leave -m out".into());
            }
            comment = Some(text.to_owned());
        } else if arg == "--user" && actor.is_none() {
            if text.is_empty() || text.len() > crate::vcs_open::ACTOR_BYTES {
                return Err("recording actor limit".into());
            }
            actor = Some(text.to_owned());
        } else if arg == "--date-override" && date.is_none() {
            if text.is_empty() || text.len() > 64 {
                return Err("recording date limit".into());
            }
            crate::date_option::resolve(Some(text), true, crate::date_option::clock())?;
            date = Some(text.to_owned());
        } else {
            return Err(unknown(arg));
        }
    }
    let from = from.ok_or_else(|| format!("capture needs --from PATH\n{USAGE}"))?;
    let name: String = name.ok_or_else(|| format!("capture needs --as NAME\n{USAGE}"))?;
    let (repository, checkout) = crate::vcs_open::infer_selection(repository, checkout)?;
    Ok(Options {
        repository,
        checkout,
        from,
        comment: comment.unwrap_or_else(|| format!("Capture {name}")),
        name,
        compartment,
        actor,
        date,
        allow_future,
    })
}

/// Admit the binding of the existing locator, and run one capture.
///
/// When the first argument is `export` or `list`, run [`export::run`] or
/// [`export::list`] instead.
/// # Arguments
/// * `args` - The exact arguments that follow the capture verb.
/// # Returns
/// Success, after the command writes the result to standard output.
/// # Errors
/// Passes on the errors of the grammar, the locator, admission, the capture, SQL and the
/// output. A capture that records nothing exits 1.
/// # Panics
/// Panics if the caller already runs inside a Tokio runtime.
pub(crate) fn run(args: &[OsString]) -> Result<(), Error> {
    match args.first().and_then(|arg| arg.to_str()) {
        Some("export") => return export::run(&args[1..]),
        Some("list") => return export::list(&args[1..]),
        _ => (),
    }
    let options = options(args)?;
    // `--from` is relative to the folder where the command runs.
    let from = std::path::absolute(&options.from)?;
    let clock = options
        .date
        .as_deref()
        .is_none_or(|date| date == "now")
        .then_some(crate::storage::ClockDate {
            allow_future: options.allow_future,
        });
    let attempt = || {
        let options = options.clone();
        let from = from.clone();
        async move {
            let date = crate::date_option::resolve(
                options.date.as_deref(),
                options.allow_future,
                crate::date_option::clock(),
            )?;
            let (mut owner, view) =
                crate::vcs_open::admit_existing(options.repository, options.checkout).await?;
            let (actor, source) =
                crate::vcs_user::choose(&mut owner, &view, options.actor.as_deref()).await?;
            let user_note = crate::vcs_user::note(&actor, source.as_ref());
            let outcome = owner
                .capture_from(
                    &view.checkout_id,
                    CaptureRequest {
                        from: &from,
                        name: &options.name,
                        compartment: options.compartment.as_deref(),
                        actor: actor.as_bytes(),
                        comment: options.comment.as_bytes(),
                        date: date.as_bytes(),
                        clock,
                    },
                    crate::vcs_open::limits(),
                    limits(),
                )
                .await?;
            Ok::<_, Error>((outcome, user_note, options.name))
        }
    };
    let (outcome, user_note, name) = tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(crate::vcs_open::retry_locked(attempt, |error: &Error| {
            crate::vcs_open::is_locked(&**error)
        }))?;
    let mut lines = Vec::new();
    let skipped = match &outcome {
        CaptureOutcome::NoChange { skipped, .. } | CaptureOutcome::Recorded { skipped, .. } => {
            skipped
        }
    };
    let skipped: Vec<String> = skipped
        .iter()
        .map(|entry| {
            format!(
                "SKIPPED {} ({}; capture reads regular files only)",
                entry.rel, entry.kind
            )
        })
        .collect();
    match outcome {
        CaptureOutcome::NoChange { .. } => {
            for line in &skipped {
                eprintln!("{line}");
            }
            return Err(NO_CHANGE.into());
        }
        CaptureOutcome::Recorded {
            compartment,
            native_name,
            changed,
            unchanged,
            moved,
            ..
        } => {
            lines.push(format!(
                "Captured {name} in the compartment {compartment}: {native_name}"
            ));
            lines.extend(changed.iter().map(|path| format!("  STORED {path}")));
            if unchanged > 0 {
                lines.push(format!("  {unchanged} unchanged"));
            }
            lines.extend(skipped);
            if !moved {
                lines.push(format!(
                    "NOTE: this working copy stays at an older check-in of the compartment {compartment}, since the capture writes no working file; gos v status says how it takes in the tip"
                ));
            }
        }
    }
    if !user_note.is_empty() {
        lines.push(user_note);
    }
    use std::io::Write;
    writeln!(std::io::stdout().lock(), "{}", lines.join("\n"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parse the arguments in the given strings.
    fn parse(args: &[&str]) -> Result<Options, Error> {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        options(&args)
    }

    /// The grammar takes each option once, names a positional argument, and needs
    /// `--from` and `--as`.
    #[test]
    fn the_grammar_takes_each_option_once() {
        let base = ["--repository", "r", "--checkout", "w"];
        let with = |more: &[&str]| {
            let mut all: Vec<&str> = base.to_vec();
            all.extend_from_slice(more);
            parse(&all)
        };
        let parsed = with(&[
            "--from",
            "p",
            "--as",
            "s",
            "-m",
            "c",
            "--compartment",
            "agent",
        ])
        .unwrap();
        assert_eq!((parsed.name.as_str(), parsed.comment.as_str()), ("s", "c"));
        assert_eq!(parsed.compartment.as_deref(), Some("agent"));
        assert_eq!(
            with(&["--from", "p", "--as", "s"]).unwrap().comment,
            "Capture s"
        );
        for (more, words) in [
            (&["export", "s"][..], "no positional argument"),
            (&["--from", "p"], "needs --as NAME"),
            (&["--as", "s"], "needs --from PATH"),
            (&["--from", "p", "--as", "a/b"], "may not hold"),
            (&["--from", "p", "--as", "s", "--as", "t"], "takes it once"),
            (
                &["--from", "p", "--as", "s", "--dry-run"],
                "does not take --dry-run",
            ),
            (
                &["--from", "p", "--as", "s", "-m", ""],
                "the comment is empty",
            ),
            (&["--from", "p", "--as"], "requires a value"),
            (&["--from", "", "--as", "s"], "names no path"),
        ] {
            let error = with(more).unwrap_err().to_string();
            assert!(error.contains(words), "{more:?}: {error}");
        }
    }
}
