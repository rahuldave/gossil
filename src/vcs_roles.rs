//! Show and replace the path roles of a repository with `roles show` and `roles set`.
//!
//! The path roles are the ordered list of Fossil glob patterns of COMP-09, in the
//! config row `gossil-agentic-glob`. A path that a pattern matches is agentic. The list
//! changes no commit. TEMPORARY until step 6 of the build order, where compartments
//! own path patterns, it guards `add`. A walk skips each new agentic path, and add
//! refuses a named one.
//!
//! `roles show` prints one
//! pattern on each line, in order. `roles set PATTERN ...` checks each pattern and
//! replaces the list in one transaction, changes no stored scope, and prints the new
//! list. Both need only the repository. `--repository REPO` names it, or else the
//! command takes the repository that the checkout of the current folder names.
//!
//! ## Recommendations
//! Keep the usage in step with the help table and with the section "Choose the
//! agentic paths" of `docs/cli.md`.
use crate::vcs_open::Access;
use std::{ffi::OsString, io::Write, path::PathBuf};

/// A boxed error of a command.
type Error = Box<dyn std::error::Error>;

/// The usage of `roles`.
pub(crate) const USAGE: &str = "Usage: gossil vcs roles show [--repository REPO]\n       gossil vcs roles set [--repository REPO] [--] PATTERN [PATTERN ...]";

/// The parsed arguments of `roles`.
#[derive(Debug, PartialEq)]
enum Request {
    /// Print the usage, for `--help` or `-h` after the subcommand.
    Help,
    /// Print the list.
    Show {
        /// The repository, or `None` for the repository of the current checkout.
        repository: Option<PathBuf>,
    },
    /// Replace the list.
    Set {
        /// The repository, or `None` for the repository of the current checkout.
        repository: Option<PathBuf>,
        /// The new patterns, in order.
        patterns: Vec<String>,
    },
}

/// Parse the arguments of `roles`.
/// # Arguments
/// * `args` - The arguments after `roles`.
/// # Returns
/// The request.
/// # Errors
/// Refuses a missing or unknown subcommand, an unknown or repeated option, a pattern
/// for `show`, no pattern for `set`, and an argument that is not UTF-8.
fn request(args: &[OsString]) -> Result<Request, Error> {
    let mut args = args.iter();
    let set = match args.next().and_then(|arg| arg.to_str()) {
        Some("show") => false,
        Some("set") => true,
        _ => return Err(USAGE.into()),
    };
    let (mut repository, mut patterns, mut options) = (None, Vec::new(), true);
    while let Some(arg) = args.next() {
        let text = arg.to_str().ok_or("roles arguments must be UTF-8")?;
        match text {
            "--help" | "-h" if options => return Ok(Request::Help),
            "--repository" if options && repository.is_none() => {
                let value = args.next().ok_or("--repository requires REPO")?;
                if value.is_empty() {
                    return Err("--repository requires REPO".into());
                }
                repository = Some(PathBuf::from(value));
            }
            "--" if options && set => options = false,
            _ if set && !(options && text.starts_with('-')) => patterns.push(text.to_owned()),
            _ => return Err(format!("unknown or repeated roles argument {text}\n{USAGE}").into()),
        }
    }
    if !set {
        return Ok(Request::Show { repository });
    }
    if patterns.is_empty() {
        return Err(format!("roles set needs at least one PATTERN\n{USAGE}").into());
    }
    Ok(Request::Set {
        repository,
        patterns,
    })
}

/// Find the repository of the command.
/// # Arguments
/// * `repository` - The `--repository` of the command line, if any.
/// # Returns
/// That repository, or the one that the locator of the nearest checkout names.
/// # Errors
/// Refuses a folder that no checkout holds, with a pointer to `--repository`.
pub(crate) fn repository_of(repository: Option<PathBuf>) -> Result<PathBuf, Error> {
    if let Some(repository) = repository {
        return Ok(repository);
    }
    let here = std::fs::canonicalize(std::env::current_dir()?)?;
    match crate::vcs_open::marker(&here)? {
        Some((_, Some(value))) => Ok(value.path()?),
        _ => Err(format!(
            "no checkout holds {}, so the command cannot find the repository; give --repository REPO",
            here.display()
        )
        .into()),
    }
}

/// Run `gos v roles`.
/// # Arguments
/// * `args` - The arguments after `roles`.
/// # Returns
/// Success after the list is printed.
/// # Errors
/// Gives the refusals of the parser, of the patterns, of the admission and of the
/// write, and output failures.
/// # Panics
/// Panics if called from an already running Tokio runtime.
pub(crate) fn run(args: &[OsString]) -> Result<(), Error> {
    // The product prints the help of `roles`, so a lone `--help` never reaches here.
    let (repository, patterns) = match request(args)? {
        Request::Help => {
            std::io::stdout()
                .lock()
                .write_all(format!("{USAGE}\n").as_bytes())?;
            return Ok(());
        }
        Request::Show { repository } => (repository_of(repository)?, None),
        Request::Set {
            repository,
            patterns,
        } => (repository_of(repository)?, Some(patterns)),
    };
    let locked = |error: &Error| crate::vcs_open::is_locked(&**error);
    let attempt = || {
        let (repository, patterns) = (repository.clone(), patterns.clone());
        async move {
            let limits = crate::vcs_open::limits();
            Ok::<_, Error>(match patterns {
                Some(patterns) => {
                    let mut owner =
                        crate::vcs_open::open_owner(&repository, limits, Access::Write).await?;
                    let patterns: Vec<&str> = patterns.iter().map(String::as_str).collect();
                    owner.set_agentic_roles(&patterns, limits).await?
                }
                None => {
                    let mut owner =
                        crate::vcs_open::open_owner(&repository, limits, Access::Read).await?;
                    owner.agentic_roles(limits).await?
                }
            })
        }
    };
    let list = tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(crate::vcs_open::retry_locked(attempt, locked))?;
    let mut text = String::new();
    for pattern in list {
        text.push_str(&pattern);
        text.push('\n');
    }
    std::io::stdout().lock().write_all(text.as_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Turn string slices into arguments.
    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    /// `show` and `set` parse with `--repository`, `--` lets a pattern start with `-`,
    /// and every other form is refused.
    #[test]
    fn roles_parses_show_and_set() {
        assert_eq!(
            request(&args(&["show"])).unwrap(),
            Request::Show { repository: None }
        );
        assert_eq!(
            request(&args(&["show", "--repository", "r"])).unwrap(),
            Request::Show {
                repository: Some(PathBuf::from("r"))
            }
        );
        assert_eq!(
            request(&args(&["set", "a/*", "--repository", "r", "b c"])).unwrap(),
            Request::Set {
                repository: Some(PathBuf::from("r")),
                patterns: vec!["a/*".into(), "b c".into()],
            }
        );
        assert_eq!(
            request(&args(&["set", "--", "-x", "--repository"])).unwrap(),
            Request::Set {
                repository: None,
                patterns: vec!["-x".into(), "--repository".into()],
            }
        );
        assert_eq!(request(&args(&["show", "--help"])).unwrap(), Request::Help);
        assert_eq!(request(&args(&["set", "a", "-h"])).unwrap(), Request::Help);
        for bad in [
            &[][..],
            &["frob"],
            &["show", "a"],
            &["show", "--"],
            &["set"],
            &["set", "--"],
            &["set", "-x"],
            &["set", "--repository"],
            &["set", "--repository", ""],
            &["set", "a", "--repository", "r", "--repository", "s"],
            &["show", "--checkout", "c"],
        ] {
            assert!(request(&args(bad)).is_err(), "{bad:?}");
        }
        use std::os::unix::ffi::OsStringExt;
        let error = request(&[OsString::from("set"), OsString::from_vec(vec![0xff])]).unwrap_err();
        assert!(error.to_string().contains("UTF-8"));
    }
}
