//! Adapt `diff`, which shows the changes of tracked files as `fossil diff` does.
//!
//! `diff` takes explicit repository and checkout selections, as the other `vcs`
//! commands do, and a `--path PATH` for each file or directory to show, relative to
//! the registered root. With no `--from`, it compares the version that the checkout
//! is at with the working files. `-r`/`--from` names the old version, and `--to` the
//! new one in place of the working files. The output is Fossil's unified diff. The
//! diff runs in the one read snapshot of a read command, takes no write lock and
//! changes nothing. A Fossil flag that this build lacks exits 69 and names the flag.
//!
//! ## Recommendations
//! Keep the output byte for byte as `fossil diff` prints it, so that `patch` takes it.
use crate::storage::{DiffRequest, TrackingLimits};
use std::{cell::Cell, ffi::OsString, io::Write, path::PathBuf};

/// Preserve grammar, admission, storage and output failures.
type Error = Box<dyn std::error::Error>;

/// The grammar of the command.
const USAGE: &str = "Usage: gos v diff --repository REPO --checkout ID [--path PATH ...] \
[-r|--from VERSION [--to VERSION]] [-c|--context N] [--brief] [-v|--verbose]";

/// The flags of `fossil diff` that this build refuses with status 69.
const REFUSED: &[&str] = &[
    "--binary",
    "--branch",
    "-b",
    "--browser",
    "--by",
    "-ci",
    "--checkin",
    "--command",
    "--dark",
    "--debug",
    "--diff-binary",
    "--exec-abs-paths",
    "--exec-rel-paths",
    "-h",
    "--versions",
    "--html",
    "-w",
    "--ignore-all-space",
    "-Z",
    "--ignore-trailing-space",
    "--invert",
    "--json",
    "--label",
    "-n",
    "--linenum",
    "--noopt",
    "-s",
    "--numstat",
    "--raw",
    "--bytoken",
    "-y",
    "--side-by-side",
    "--yy",
    "--strip-trailing-cr",
    "--tcl",
    "--tclsh",
    "--tk",
    "--undo",
    "--webpage",
    "-W",
    "--width",
];

/// The parsed command line.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Options {
    /// The repository path.
    repository: PathBuf,
    /// The checkout identity.
    checkout: String,
    /// The files and directories to show.
    paths: Vec<String>,
    /// The version name of `--from`.
    from: Option<String>,
    /// The version name of `--to`.
    to: Option<String>,
    /// The lines of context.
    context: i32,
    /// Whether `--brief` asks for one line for each changed file.
    brief: bool,
    /// Whether `-v`/`--verbose` asks for the whole text of an added, removed or missing file.
    verbose: bool,
}

/// Take the UTF-8 value of an option.
/// # Arguments
/// * `args` - The rest of the arguments.
/// * `flag` - The option, for the refusal.
/// * `what` - The name of the value, for the refusal.
/// # Returns
/// The value.
/// # Errors
/// Refuses a missing value and one that is not UTF-8.
fn value<'a>(
    args: &mut impl Iterator<Item = &'a OsString>,
    flag: &str,
    what: &str,
) -> Result<String, Error> {
    let value = args.next().ok_or(format!("{flag} requires {what}"))?;
    Ok(value
        .to_str()
        .ok_or(format!("{flag} {what} must be UTF-8"))?
        .to_owned())
}

/// Parse the arguments of `diff`.
/// # Arguments
/// * `args` - The arguments after the command name.
/// * `limits` - The path ceilings.
/// # Returns
/// The options.
/// # Errors
/// Refuses an unsupported Fossil flag (as [`crate::storage::Unsupported`]), an
/// unknown or repeated option, a positional file, a missing value, a value that is
/// not UTF-8, and too many or too long paths.
fn options(args: &[OsString], limits: TrackingLimits) -> Result<Options, Error> {
    let (mut repository, mut checkout, mut from, mut to, mut context) =
        (None, None, None, None, None);
    let (mut brief, mut verbose, mut internal, mut unified) = (false, false, false, false);
    let mut paths = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if let Some(flag) = crate::vcs_open::refused_flag(arg, REFUSED) {
            return Err(Box::new(crate::storage::Unsupported(format!(
                "gossil: diff does not support {flag} in this build"
            ))));
        }
        let text = arg.to_str().ok_or("diff arguments must be UTF-8")?;
        match text {
            "--repository" if repository.is_none() => {
                repository = Some(PathBuf::from(
                    args.next().ok_or("--repository requires REPO")?,
                ));
            }
            "--checkout" if checkout.is_none() => {
                let id = value(&mut args, "--checkout", "ID")?;
                if id.is_empty() || id.len() > 1024 || id.contains('\0') {
                    return Err("checkout identity limit or spelling".into());
                }
                checkout = Some(id);
            }
            "--path" => {
                let path = value(&mut args, "--path", "PATH")?;
                if path.len() > limits.path_bytes {
                    return Err("tracking path limit".into());
                }
                if paths.len() >= limits.paths {
                    return Err(crate::vcs_tracking::too_many_paths("diff", limits.paths).into());
                }
                paths.push(path);
            }
            "-r" | "--from" if from.is_none() => from = Some(value(&mut args, text, "VERSION")?),
            "--to" if to.is_none() => to = Some(value(&mut args, text, "VERSION")?),
            "-c" | "--context" if context.is_none() => context = Some(value(&mut args, text, "N")?),
            "--brief" if !brief => brief = true,
            "-v" | "--verbose" | "-N" | "--new-file" if !verbose => verbose = true,
            // Gossil has no external diff program, so the internal diff is the only one.
            "-i" | "--internal" if !internal => internal = true,
            "--unified" if !unified => unified = true,
            _ if !text.starts_with('-') => {
                return Err(format!(
                    "diff names each file with --path PATH, not {text:?}\n{USAGE}"
                )
                .into());
            }
            _ => return Err(format!("unknown or duplicate diff option {text}\n{USAGE}").into()),
        }
    }
    Ok(Options {
        repository: repository.ok_or("diff requires --repository REPO")?,
        checkout: checkout.ok_or("diff requires --checkout ID")?,
        paths,
        from,
        to,
        context: crate::diff::unified::context_lines(context.as_deref()),
        brief,
        verbose,
    })
}

/// Run `diff`.
///
/// The text goes to standard output as it comes, so a refusal after some files, such
/// as a named path that matched nothing, leaves their changes printed, as in Fossil.
/// The command tries a locked database again only while it has printed nothing.
/// # Arguments
/// * `args` - The arguments after the command name.
/// # Returns
/// Success after the output.
/// # Errors
/// Gives the refusals of the parser and of the engine, and output failures.
/// # Panics
/// Panics if called from an already running Tokio runtime.
pub(crate) fn run(args: &[OsString]) -> Result<(), Error> {
    let tracking = crate::vcs_open::tracking_limits();
    let options = options(args, tracking)?;
    let printed = Cell::new(false);
    let attempt = || {
        let options = options.clone();
        let printed = &printed;
        async move {
            let (mut owner, view) =
                crate::vcs_open::admit_existing_read(options.repository, options.checkout).await?;
            let mut stdout = std::io::BufWriter::new(std::io::stdout().lock());
            let mut out = |bytes: &[u8]| {
                printed.set(true);
                stdout.write_all(bytes)
            };
            let result = owner
                .diff_files(
                    &view.checkout_id,
                    DiffRequest {
                        from: options.from.as_deref(),
                        to: options.to.as_deref(),
                        paths: &options.paths,
                        brief: options.brief,
                        verbose: options.verbose,
                        context: options.context,
                    },
                    crate::vcs_open::limits(),
                    tracking,
                    &mut out,
                )
                .await;
            // The text before a refusal goes out before the refusal, as in Fossil.
            stdout.flush()?;
            result?;
            Ok::<(), Error>(())
        }
    };
    tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(crate::vcs_open::retry_locked(attempt, |error: &Error| {
            !printed.get() && crate::vcs_open::is_locked(&**error)
        }))
}

#[cfg(test)]
mod tests {
    //! Check the grammar without a repository.
    use super::*;

    /// Turn string slices into arguments.
    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    /// The parser takes each option once, and refuses each other form with a reason.
    #[test]
    fn flags_parse_or_name_what_is_wrong() {
        let limits = crate::vcs_open::tracking_limits();
        let base = ["--repository", "r", "--checkout", "c"];
        let with = |extra: &[&str]| {
            let mut all = base.to_vec();
            all.extend_from_slice(extra);
            args(&all)
        };
        let plain = options(&with(&[]), limits).unwrap();
        assert_eq!(
            plain,
            Options {
                repository: PathBuf::from("r"),
                checkout: "c".into(),
                paths: Vec::new(),
                from: None,
                to: None,
                context: 5,
                brief: false,
                verbose: false,
            }
        );
        let full = options(
            &with(&[
                "--path",
                "b",
                "-r",
                "prev",
                "--to",
                "tip",
                "-c",
                "2",
                "--brief",
                "-v",
                "-i",
                "--unified",
                "--path",
                "a",
            ]),
            limits,
        )
        .unwrap();
        assert_eq!(full.paths, ["b", "a"]);
        assert_eq!(
            (full.from.as_deref(), full.to.as_deref()),
            (Some("prev"), Some("tip"))
        );
        assert_eq!((full.context, full.brief, full.verbose), (2, true, true));
        let long = options(
            &with(&["--from", "x", "--context", "-1", "--verbose", "--internal"]),
            limits,
        )
        .unwrap();
        assert_eq!((long.from.as_deref(), long.context), (Some("x"), 0x7ffffff));
        for flag in ["-N", "--new-file"] {
            assert!(options(&with(&[flag]), limits).unwrap().verbose, "{flag}");
        }
        for flag in REFUSED {
            for form in [flag.to_string(), format!("{flag}=x")] {
                let error = options(&with(&[&form, "x"]), limits).unwrap_err();
                assert!(crate::storage::unsupported(&*error), "{form}");
                assert!(error.to_string().contains(&format!(" {flag} ")), "{error}");
            }
        }
        for (extra, words) in [
            (&["a"][..], "not \"a\""),
            (&["--path"], "--path requires PATH"),
            (&["-r"], "-r requires VERSION"),
            (&["--to"], "--to requires VERSION"),
            (&["-c"], "-c requires N"),
            (&["-r", "x", "--from", "y"], "duplicate diff option --from"),
            (&["--to", "x", "--to", "y"], "duplicate diff option --to"),
            (&["-c", "1", "-c", "2"], "duplicate diff option -c"),
            (&["--brief", "--brief"], "duplicate diff option --brief"),
            (&["-v", "-N"], "duplicate diff option -N"),
            (&["-i", "-i"], "duplicate diff option -i"),
            (
                &["--unified", "--unified"],
                "duplicate diff option --unified",
            ),
            (&["--frob"], "unknown or duplicate diff option --frob"),
            (
                &["--context=3"],
                "unknown or duplicate diff option --context=3",
            ),
            (&["--checkout", "d"], "duplicate"),
            (&["--repository", "s"], "duplicate"),
        ] {
            let error = options(&with(extra), limits).unwrap_err();
            assert!(!crate::storage::unsupported(&*error), "{extra:?}");
            assert!(error.to_string().contains(words), "{extra:?}: {error}");
        }
        let missing = options(&args(&["--checkout", "c"]), limits).unwrap_err();
        assert!(missing.to_string().contains("--repository REPO"));
        let missing = options(&args(&["--repository", "r"]), limits).unwrap_err();
        assert!(missing.to_string().contains("--checkout ID"));
        for bad in [&["--checkout", ""][..], &["--checkout"], &["--repository"]] {
            assert!(options(&args(bad), limits).is_err(), "{bad:?}");
        }
        let nul = options(&args(&["--repository", "r", "--checkout", "a\0b"]), limits);
        assert!(nul.unwrap_err().to_string().contains("checkout identity"));
        let long = "p".repeat(limits.path_bytes + 1);
        let error = options(&with(&["--path", &long]), limits).unwrap_err();
        assert_eq!(error.to_string(), "tracking path limit");
        let few = TrackingLimits { paths: 1, ..limits };
        let error = options(&with(&["--path", "a", "--path", "b"]), few).unwrap_err();
        assert!(error.to_string().contains("diff"), "{error}");
        use std::os::unix::ffi::OsStringExt;
        let invalid = || OsString::from_vec(vec![0xff]);
        for (flag, words) in [
            ("--checkout", "--checkout ID must be UTF-8"),
            ("--path", "--path PATH must be UTF-8"),
            ("-r", "-r VERSION must be UTF-8"),
        ] {
            let error = options(&[OsString::from(flag), invalid()], limits).unwrap_err();
            assert_eq!(error.to_string(), words);
        }
        let error = options(&[invalid()], limits).unwrap_err();
        assert_eq!(error.to_string(), "diff arguments must be UTF-8");
    }
}
