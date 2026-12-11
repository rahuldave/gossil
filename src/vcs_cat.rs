//! Adapt `cat`, which prints recorded files of a version on standard output.
//!
//! `cat` reads the repository and the checkout from the locator of the current folder,
//! as the other `vcs` commands do, and a `--path PATH` for each file, relative to the
//! current folder, as in `fossil cat`.
//! It prints the bytes of each file one after the other, with nothing between them,
//! as `fossil cat` does. With no `-r`, it reads the version that the checkout is at.
//! The read runs in the one read snapshot of a read command, takes no write lock and
//! changes nothing. A Fossil flag that this build lacks exits 69 and names the flag.
//!
//! ## Recommendations
//! Keep the output raw. Add no newline, and do not convert the bytes.
use crate::storage::{CatRequest, TrackingLimits};
use std::{cell::Cell, ffi::OsString, io::Write, path::PathBuf};

/// Preserve grammar, admission, storage and output failures.
type Error = Box<dyn std::error::Error>;

/// The grammar of the command.
const USAGE: &str = "Usage: gos v cat [--repository REPO] [--checkout ID] --path PATH [--path PATH ...] [-r VERSION] [--compartment NAME]";

/// The flags of `fossil cat` that this build refuses with status 69.
const REFUSED: &[&str] = &["-o", "--out", "-R"];

/// The parsed command line.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Options {
    /// The repository path.
    repository: PathBuf,
    /// The checkout identity.
    checkout: String,
    /// The paths, in the order of the output.
    paths: Vec<String>,
    /// The version name of `-r`, or `None` for the version of the checkout.
    version: Option<String>,
    /// The value of `--compartment`, or `None` for the code and every compartment.
    compartment: Option<String>,
}

/// Parse the arguments of `cat`.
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
    let (mut repository, mut checkout, mut version, mut compartment) = (None, None, None, None);
    let mut paths = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        // Fossil also takes `--out=FILE`, so the refusal reads the name before `=`.
        if let Some(flag) = crate::vcs_open::refused_flag(arg, REFUSED) {
            return Err(Box::new(crate::storage::Unsupported(format!(
                "gossil: cat does not support {flag} in this build"
            ))));
        }
        let text = arg.to_str().ok_or("cat arguments must be UTF-8")?;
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
                    return Err(crate::vcs_tracking::too_many_paths("cat", limits.paths).into());
                }
                paths.push(value.to_owned());
            }
            "-r" | "--revision" if version.is_none() => {
                let value = args
                    .next()
                    .ok_or("-r requires VERSION")?
                    .to_str()
                    .ok_or("version must be UTF-8")?;
                version = Some(value.to_owned());
            }
            "--compartment" if compartment.is_none() => {
                compartment = Some(crate::vcs_open::compartment_name(
                    "cat",
                    args.next().map(OsString::as_os_str),
                )?);
            }
            _ if !text.starts_with('-') => {
                return Err(
                    format!("cat names each file with --path PATH, not {text:?}\n{USAGE}").into(),
                );
            }
            _ => return Err(format!("unknown or duplicate cat option {text}\n{USAGE}").into()),
        }
    }
    if paths.is_empty() {
        return Err(format!("cat requires --path PATH\n{USAGE}").into());
    }
    let (repository, checkout) = crate::vcs_open::infer_selection(repository, checkout)?;
    // Each path is relative to the current folder, as in Fossil and Git.
    let paths = crate::vcs_open::tree_paths(paths)?;
    Ok(Options {
        repository,
        checkout,
        paths,
        version,
        compartment,
    })
}

/// Run `cat`.
///
/// The bytes of each file go to standard output as soon as the file is read, so a
/// failure at a later file leaves the files before it printed, as in Fossil. The
/// command tries a locked database again only while it has printed nothing.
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
            let mut stdout = std::io::stdout().lock();
            let mut out = |bytes: &[u8]| {
                printed.set(true);
                stdout.write_all(bytes)
            };
            let note = owner
                .cat_files(
                    &view.checkout_id,
                    CatRequest {
                        version: options.version.as_deref(),
                        paths: &options.paths,
                        compartment: options.compartment.as_deref(),
                    },
                    crate::vcs_open::limits(),
                    tracking,
                    &mut out,
                )
                .await?;
            stdout.flush()?;
            if let Some(note) = note {
                eprintln!("{note}");
            }
            Ok::<(), Error>(())
        }
    };
    tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(crate::vcs_open::retry_locked(attempt, |error: &Error| {
            crate::vcs_open::retry_unprinted(printed.get(), &**error)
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

    /// The parser keeps the paths in order, takes one version, and refuses each
    /// other form with a reason.
    #[test]
    fn flags_parse_or_name_what_is_wrong() {
        let limits = crate::vcs_open::tracking_limits();
        let base = ["--repository", "r", "--checkout", "c"];
        let with = |extra: &[&str]| {
            let mut all = base.to_vec();
            all.extend_from_slice(extra);
            args(&all)
        };
        let parsed = options(&with(&["--path", "b", "-r", "prev", "--path", "a"]), limits).unwrap();
        assert_eq!(parsed.paths, ["b", "a"]);
        assert_eq!(parsed.version.as_deref(), Some("prev"));
        assert_eq!(parsed.repository, PathBuf::from("r"));
        assert_eq!(parsed.checkout, "c");
        let long = options(&with(&["--revision", "tip", "--path", "a"]), limits).unwrap();
        assert_eq!(long.version.as_deref(), Some("tip"));
        assert_eq!(
            options(&with(&["--path", "a"]), limits).unwrap().version,
            None
        );
        for flag in REFUSED {
            let error = options(&with(&[flag, "x", "--path", "a"]), limits).unwrap_err();
            assert!(crate::storage::unsupported(&*error), "{flag}");
            assert!(error.to_string().contains(flag), "{flag}");
            // The `--name=value` form is refused by the name, even with a value that is
            // not UTF-8.
            let mut joined = OsString::from(format!("{flag}="));
            joined.push(<OsString as std::os::unix::ffi::OsStringExt>::from_vec(
                vec![0xff],
            ));
            for form in [OsString::from(format!("{flag}=x")), joined] {
                let mut all = with(&["--path", "a"]);
                all.push(form);
                let error = options(&all, limits).unwrap_err();
                assert!(crate::storage::unsupported(&*error), "{flag}");
                assert!(error.to_string().contains(&format!(" {flag} ")), "{error}");
            }
        }
        // A path may hold `=`, and a word that starts with no `-` is not a flag.
        let parsed = options(&with(&["--path", "-o=x"]), limits).unwrap();
        assert_eq!(parsed.paths, ["-o=x"]);
        for (extra, words) in [
            (&["a"][..], "not \"a\""),
            (&[][..], "requires --path"),
            (&["--path"], "--path requires PATH"),
            (&["--path", "a", "-r"], "-r requires VERSION"),
            (
                &["--path", "a", "-r", "x", "-r", "y"],
                "duplicate cat option -r",
            ),
            (
                &["--path", "a", "--frob"],
                "unknown or duplicate cat option --frob",
            ),
            (&["--path", "a", "--checkout", "d"], "duplicate"),
            (&["--path", "a", "--repository", "s"], "duplicate"),
        ] {
            let error = options(&with(extra), limits).unwrap_err();
            assert!(!crate::storage::unsupported(&*error), "{extra:?}");
            assert!(error.to_string().contains(words), "{extra:?}: {error}");
        }
        let missing = options(&args(&["--checkout", "c", "--path", "a"]), limits).unwrap_err();
        assert!(missing.to_string().contains("--repository REPO"));
        let missing = options(&args(&["--repository", "r", "--path", "a"]), limits).unwrap_err();
        assert!(missing.to_string().contains("--checkout ID"));
        for bad in [&["--checkout", ""][..], &["--checkout"], &["--repository"]] {
            assert!(options(&args(bad), limits).is_err(), "{bad:?}");
        }
        let nul = options(
            &args(&["--repository", "r", "--checkout", "a\0b", "--path", "a"]),
            limits,
        );
        assert!(nul.unwrap_err().to_string().contains("checkout identity"));
        let long = "p".repeat(limits.path_bytes + 1);
        let error = options(&with(&["--path", &long]), limits).unwrap_err();
        assert_eq!(error.to_string(), "tracking path limit");
        let few = TrackingLimits { paths: 1, ..limits };
        let error = options(&with(&["--path", "a", "--path", "b"]), few).unwrap_err();
        assert!(error.to_string().contains("cat"), "{error}");
        use std::os::unix::ffi::OsStringExt;
        let invalid = || OsString::from_vec(vec![0xff]);
        for (flag, words) in [
            ("--checkout", "checkout ID must be UTF-8"),
            ("--path", "tracking path must be UTF-8"),
            ("-r", "version must be UTF-8"),
        ] {
            let error = options(&[OsString::from(flag), invalid()], limits).unwrap_err();
            assert_eq!(error.to_string(), words);
        }
        let error = options(&[invalid()], limits).unwrap_err();
        assert_eq!(error.to_string(), "cat arguments must be UTF-8");
    }
}
