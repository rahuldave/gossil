//! Adapt `gos v capture export` and `gos v capture list` for the CLI.
//!
//! `export` writes each captured file of one NAME at one check-in C into a new folder,
//! and prints an `EXPORTED REL` line for each file once the folder holds them all.
//! `list` prints each capture at the tip of each compartment. Both read the SQLite file
//! in one read snapshot, take no write lock and write no row. See
//! [`crate::storage::LocalOwnerRepository::capture_export`] for the rules.
//!
//! ## Recommendations
//! Print the `EXPORTED` lines once DIR holds every file, because a stopped export leaves
//! no DIR.
use crate::storage::{CaptureExportRequest, capture_shown as shown};
use std::{
    ffi::{OsStr, OsString},
    io::Write,
    path::PathBuf,
};

/// Preserve grammar, admission, storage and output failures.
type Error = Box<dyn std::error::Error>;

/// The usage line of export.
const EXPORT_USAGE: &str = "Usage: gossil vcs capture export [-r VERSION] --as NAME --to DIR [--compartment NAME] [--repository REPO] [--checkout ID]";

/// The usage line of list.
const LIST_USAGE: &str =
    "Usage: gossil vcs capture list [--compartment NAME] [--repository REPO] [--checkout ID]";

/// The selections of the command line of export or list.
#[derive(Clone, Debug, Default)]
struct Options {
    /// `--repository REPO`.
    repository: Option<PathBuf>,
    /// `--checkout ID`.
    checkout: Option<String>,
    /// `-r VERSION`.
    version: Option<String>,
    /// `--as NAME`.
    name: Option<String>,
    /// `--to DIR`.
    to: Option<PathBuf>,
    /// `--compartment NAME`.
    compartment: Option<String>,
}

/// Parse the command line of export or list.
/// # Arguments
/// * `command` - `export` or `list`.
/// * `args` - The arguments after the command.
/// * `usage` - The usage line.
/// # Returns
/// The options.
/// # Errors
/// Refuses a positional argument, an unknown or repeated option, an option that the
/// command does not take, a missing value, a value that is not UTF-8, an empty `--to`,
/// and a NAME that a check-in cannot hold.
fn options(command: &str, args: &[OsString], usage: &str) -> Result<Options, Error> {
    let export = command == "export";
    if args.len() > 32 {
        return Err(format!("capture {command} takes at most 32 arguments\n{usage}").into());
    }
    let mut options = Options::default();
    let mut args = args.iter();
    let label = format!("capture {command}");
    while let Some(arg) = args.next() {
        if !arg.as_encoded_bytes().starts_with(b"-") {
            return Err(format!(
                "capture {command} takes no positional argument, and {} is one\n{usage}",
                arg.to_string_lossy()
            )
            .into());
        }
        if let Some(value) = crate::vcs_open::compartment_option(
            &label,
            arg,
            &mut args,
            options.compartment.is_some(),
        ) {
            options.compartment = Some(value?);
            continue;
        }
        let arg: &OsStr = if arg == "--revision" {
            OsStr::new("-r")
        } else {
            arg
        };
        let known = match arg.to_str() {
            Some("--repository" | "--checkout") => true,
            Some("-r" | "--as" | "--to") => export,
            _ => false,
        };
        let unknown = || -> Error {
            format!(
                "capture {command} does not take {}, or takes it once\n{usage}",
                arg.to_string_lossy()
            )
            .into()
        };
        if !known {
            return Err(unknown());
        }
        let value = args
            .next()
            .ok_or_else(|| format!("{} requires a value\n{usage}", arg.to_string_lossy()))?;
        if arg == "--repository" && options.repository.is_none() {
            options.repository = Some(PathBuf::from(value));
            continue;
        }
        if arg == "--to" && options.to.is_none() {
            if value.is_empty() {
                return Err("capture export --to names no folder".into());
            }
            options.to = Some(PathBuf::from(value));
            continue;
        }
        let text = value
            .to_str()
            .ok_or_else(|| format!("{} must be UTF-8", arg.to_string_lossy()))?;
        if arg == "--as" && options.name.is_none() {
            crate::storage::check_capture_name(text)?;
            options.name = Some(text.to_owned());
        } else if arg == "--checkout" && options.checkout.is_none() {
            if text.is_empty() || text.len() > 1024 {
                return Err("checkout identity limit or spelling".into());
            }
            options.checkout = Some(text.to_owned());
        } else if arg == "-r" && options.version.is_none() {
            if text.is_empty() {
                return Err("capture export -r names no version".into());
            }
            options.version = Some(text.to_owned());
        } else {
            return Err(unknown());
        }
    }
    if export {
        if options.name.is_none() {
            return Err(format!("capture export needs --as NAME\n{usage}").into());
        }
        if options.to.is_none() {
            return Err(format!("capture export needs --to DIR\n{usage}").into());
        }
    }
    Ok(options)
}

/// Run `gos v capture export`.
/// # Arguments
/// * `args` - The arguments after `export`.
/// # Returns
/// Success after the files and the summary are written.
/// # Errors
/// Gives the refusals of the parser and of the export, and output failures.
/// # Panics
/// Panics if called from an already running Tokio runtime.
pub(super) fn run(args: &[OsString]) -> Result<(), Error> {
    let options = options("export", args, EXPORT_USAGE)?;
    let (repository, checkout) =
        crate::vcs_open::infer_selection(options.repository.clone(), options.checkout.clone())?;
    // `--to` is relative to the folder where the command runs, which the export resolves.
    let to = options.to.clone().unwrap_or_default();
    let attempt = || {
        let (repository, checkout) = (repository.clone(), checkout.clone());
        let (options, to) = (options.clone(), to.clone());
        async move {
            let (mut owner, view) =
                crate::vcs_open::admit_existing_read(repository, checkout).await?;
            let outcome = owner
                .capture_export(
                    &view.checkout_id,
                    CaptureExportRequest {
                        version: options.version.as_deref(),
                        name: options.name.as_deref().unwrap_or_default(),
                        to: &to,
                        compartment: options.compartment.as_deref(),
                    },
                    crate::vcs_open::limits(),
                    crate::vcs_open::tracking_limits(),
                )
                .await?;
            Ok::<_, Error>((outcome, options))
        }
    };
    let (outcome, options) = tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(crate::vcs_open::retry_locked(attempt, |error: &Error| {
            crate::vcs_open::retry_unprinted(false, &**error)
        }))?;
    // DIR holds every file now, so a failed line says so.
    let count = outcome.files.len();
    let dir = shown(&outcome.dir.to_string_lossy());
    let mut stdout = std::io::stdout().lock();
    let lines = outcome
        .files
        .iter()
        .try_for_each(|rel| writeln!(stdout, "EXPORTED {}", shown(rel)))
        .and_then(|()| {
            writeln!(
                stdout,
                "Exported {count} {} of the capture {} of the compartment {} at {} into {dir}",
                if count == 1 { "file" } else { "files" },
                shown(options.name.as_deref().unwrap_or_default()),
                outcome.compartment,
                outcome.version,
            )
        })
        .and_then(|()| stdout.flush());
    lines.map_err(|error| {
        format!(
            "capture export wrote all {count} files into {dir}, and cannot print its lines: {error}"
        )
        .into()
    })
}

/// Run `gos v capture list`.
/// # Arguments
/// * `args` - The arguments after `list`.
/// # Returns
/// Success after the lines are written.
/// # Errors
/// Gives the refusals of the parser and of the read, and output failures.
/// # Panics
/// Panics if called from an already running Tokio runtime.
pub(super) fn list(args: &[OsString]) -> Result<(), Error> {
    let options = options("list", args, LIST_USAGE)?;
    let (repository, checkout) =
        crate::vcs_open::infer_selection(options.repository.clone(), options.checkout.clone())?;
    let attempt = || {
        let (repository, checkout) = (repository.clone(), checkout.clone());
        let compartment = options.compartment.clone();
        async move {
            let (mut owner, view) =
                crate::vcs_open::admit_existing_read(repository, checkout).await?;
            let entries = owner
                .capture_list(
                    &view.checkout_id,
                    compartment.as_deref(),
                    crate::vcs_open::limits(),
                )
                .await?;
            let mut stdout = std::io::stdout().lock();
            for entry in entries {
                let purged = if entry.purged > 0 {
                    format!(", {} purged", entry.purged)
                } else {
                    String::new()
                };
                writeln!(
                    stdout,
                    "{} in {}: {} {}{purged}, at {}",
                    shown(&entry.name),
                    entry.compartment,
                    entry.files,
                    if entry.files == 1 { "file" } else { "files" },
                    entry.tip
                )?;
            }
            Ok::<(), Error>(())
        }
    };
    tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(crate::vcs_open::retry_locked(attempt, |error: &Error| {
            crate::vcs_open::is_locked(&**error)
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parse the arguments in the given strings.
    fn parse(command: &str, args: &[&str]) -> Result<Options, Error> {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        options(command, &args, "usage")
    }

    /// Export needs `--as` and `--to`, takes each option once, and list takes neither.
    #[test]
    fn the_grammar_takes_each_option_once() {
        let parsed = parse(
            "export",
            &[
                "-r",
                "abc",
                "--as",
                "s",
                "--to",
                "d",
                "--compartment",
                "agent",
            ],
        )
        .unwrap();
        assert_eq!(parsed.version.as_deref(), Some("abc"));
        assert_eq!(parsed.name.as_deref(), Some("s"));
        assert_eq!(parsed.to, Some(PathBuf::from("d")));
        assert_eq!(parsed.compartment.as_deref(), Some("agent"));
        let long = parse("export", &["--revision", "tip", "--as", "s", "--to", "d"]).unwrap();
        assert_eq!(long.version.as_deref(), Some("tip"));
        assert!(parse("list", &[]).unwrap().compartment.is_none());
        for (command, more, words) in [
            ("export", &["--to", "d"][..], "needs --as NAME"),
            ("export", &["--as", "s"], "needs --to DIR"),
            ("export", &["--as", "s", "--to", ""], "names no folder"),
            ("export", &["--as", "a/b", "--to", "d"], "may not hold"),
            (
                "export",
                &["--as", "s", "--to", "d", "--to", "e"],
                "takes it once",
            ),
            (
                "export",
                &["--as", "s", "--to", "d", "-r", "x", "-r", "y"],
                "takes it once",
            ),
            (
                "export",
                &["--as", "s", "--to", "d", "-r", ""],
                "names no version",
            ),
            (
                "export",
                &["--as", "s", "--to", "d", "x"],
                "no positional argument",
            ),
            (
                "export",
                &["--as", "s", "--to", "d", "--from", "p"],
                "does not take --from",
            ),
            ("export", &["--as"], "requires a value"),
            ("list", &["--as", "s"], "does not take --as"),
            ("list", &["--to", "d"], "does not take --to"),
            ("list", &["-r", "tip"], "does not take -r"),
            ("list", &["x"], "no positional argument"),
            (
                "list",
                &["--compartment", "a", "--compartment", "b"],
                "takes --compartment once",
            ),
        ] {
            let error = parse(command, more).unwrap_err().to_string();
            assert!(error.contains(words), "{command} {more:?}: {error}");
        }
    }
}
