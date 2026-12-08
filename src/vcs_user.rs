//! Choose the user of a command that writes an artifact, and run `gos v user default`.
//!
//! `commit`, `branch new`, `branch close`, `branch reopen`, `tag add` and `tag cancel`
//! take `--user USER`. Without it they take the default user, in the order of
//! Fossil's `user_select`. The order is the default of the checkout, the default of
//! the repository, then the first of `GOSSIL_USER`, `USER`, `LOGNAME` and `USERNAME`
//! that names a login of the repository. `GOSSIL_USER` takes the place of Fossil's `FOSSIL_USER`,
//! as in `gos v init`. A command that took the default prints the user and its source,
//! so that no history takes an author that the person did not see.
//!
//! `gos v user default NAME` sets the default of the checkout, as
//! `fossil user default NAME` does in a checkout. `gos v user default` prints the user
//! that a commit would take, and `-v` adds its source.
//!
//! ## Recommendations
//! Keep [`VARIABLES`](crate::vcs_user::VARIABLES) the same list as `default_administrator` in `vcs_init.rs`, so that a
//! commit takes the user that `gos v init` made the administrator.
use crate::storage::{CheckoutView, LocalOwnerRepository, UserSource};
use std::{ffi::OsString, io::Write, path::PathBuf};

/// A boxed error of a command.
type Error = Box<dyn std::error::Error>;

/// The environment variables that name the user, in order.
pub(crate) const VARIABLES: [&str; 4] = ["GOSSIL_USER", "USER", "LOGNAME", "USERNAME"];

/// The usage of `user`.
pub(crate) const USAGE: &str =
    "Usage: gossil vcs user default [--repository REPO] [--checkout ID] [-v|--verbose] [USER]";

/// The refusal when no source names the user.
const UNKNOWN: &str = "cannot tell who you are: give --user USER, set GOSSIL_USER or USER to a login of the repository, or set a default with gos v user default USER";

/// Read the environment variables that name the user.
/// # Returns
/// Each variable of [`VARIABLES`] that is set to UTF-8 text, with its value, in order.
pub(crate) fn environment() -> Vec<(&'static str, String)> {
    VARIABLES
        .iter()
        .filter_map(|name| {
            std::env::var_os(name)
                .and_then(|value| value.into_string().ok())
                .map(|value| (*name, value))
        })
        .collect()
}

/// Choose the user of a write.
/// # Arguments
/// * `owner` - The admitted repository.
/// * `view` - The admitted checkout.
/// * `explicit` - The `--user` of the command line, if any.
/// # Returns
/// The user, and its source when the command line did not give it.
/// # Errors
/// Refuses a write when no source names a user, and gives the failures of the read.
pub(crate) async fn choose(
    owner: &mut LocalOwnerRepository,
    view: &CheckoutView,
    explicit: Option<&str>,
) -> Result<(String, Option<UserSource>), Error> {
    if let Some(name) = explicit {
        return Ok((name.to_owned(), None));
    }
    let found = owner
        .default_user(&view.checkout_id, &environment(), crate::vcs_open::limits())
        .await?;
    let (name, source) = found.ok_or(UNKNOWN)?;
    Ok((name, Some(source)))
}

/// Give the line that names the user that a write took by default.
/// # Arguments
/// * `name` - The user.
/// * `source` - Where it came from, or `None` for `--user`.
/// # Returns
/// The line, such as `User: ann (from USER)`, or nothing for `--user`.
pub(crate) fn note(name: &str, source: Option<&UserSource>) -> String {
    source.map_or_else(String::new, |source| {
        format!("User: {name} (from {})", source.words())
    })
}

/// The parsed arguments of `user`.
#[derive(Debug, PartialEq)]
enum Request {
    /// Print or set the default user.
    Default {
        /// The repository.
        repository: PathBuf,
        /// The checkout.
        checkout: String,
        /// The new default, `Some("")` to clear it, or `None` to print it.
        user: Option<String>,
        /// `-v`: also print where the user came from.
        verbose: bool,
    },
}

/// Parse the arguments of `user`.
/// # Arguments
/// * `args` - The arguments after `user`.
/// # Returns
/// The request.
/// # Errors
/// Refuses each subcommand other than `default` with status 69, and a missing,
/// repeated or unknown option or argument.
fn request(args: &[OsString]) -> Result<Request, Error> {
    let mut args = args.iter();
    match args.next().and_then(|arg| arg.to_str()) {
        Some("default") => {}
        Some(other @ ("capabilities" | "contact" | "list" | "ls" | "new" | "password")) => {
            return Err(Box::new(crate::storage::Unsupported(format!(
                "user {other}; this build runs only gos v user default"
            ))));
        }
        _ => return Err(USAGE.into()),
    }
    let (mut repository, mut checkout, mut user) = (None, None, None);
    let mut verbose = false;
    while let Some(arg) = args.next() {
        let text = arg.to_str().ok_or("user arguments must be UTF-8")?;
        match text {
            "--repository" if repository.is_none() => {
                repository = Some(PathBuf::from(
                    args.next().ok_or("--repository requires REPO")?,
                ));
            }
            "--checkout" if checkout.is_none() => {
                checkout = Some(
                    args.next()
                        .and_then(|value| value.to_str())
                        .ok_or("--checkout requires a UTF-8 ID")?
                        .to_owned(),
                );
            }
            "-v" | "--verbose" if !verbose => verbose = true,
            _ if !text.starts_with('-') && user.is_none() => user = Some(text.to_owned()),
            _ => return Err(format!("unknown or repeated user argument {text}\n{USAGE}").into()),
        }
    }
    let (repository, checkout) = crate::vcs_open::infer_selection(repository, checkout)?;
    Ok(Request::Default {
        repository,
        checkout,
        user,
        verbose,
    })
}

/// Run `gos v user`.
/// # Arguments
/// * `args` - The arguments after `user`.
/// # Returns
/// Success after the output.
/// # Errors
/// Gives the refusals of the parser, of the admission and of the write, and output
/// failures. With no user to print, it refuses as a commit would.
/// # Panics
/// Panics if called from an already running Tokio runtime.
pub(crate) fn run(args: &[OsString]) -> Result<(), Error> {
    // The product prints the help of `user`, so a lone `--help` never reaches here.
    let Request::Default {
        repository,
        checkout,
        user,
        verbose,
    } = request(args)?;
    let locked = |error: &Error| crate::vcs_open::is_locked(&**error);
    let attempt = || {
        let (repository, checkout, user) = (repository.clone(), checkout.clone(), user.clone());
        async move {
            let (mut owner, view) = crate::vcs_open::admit_existing(repository, checkout).await?;
            if let Some(name) = &user {
                // An empty name, or `nobody`, clears the default, as in Fossil.
                let clear = name.is_empty() || name.eq_ignore_ascii_case("nobody");
                owner
                    .set_default_user(
                        &view.checkout_id,
                        (!clear).then_some(name.as_str()),
                        crate::vcs_open::limits(),
                    )
                    .await?;
                if !verbose {
                    return Ok(None);
                }
            }
            let (name, source) = choose(&mut owner, &view, None).await?;
            Ok::<_, Error>(Some((name, source)))
        }
    };
    let chosen = tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(crate::vcs_open::retry_locked(attempt, locked))?;
    if let Some((name, source)) = chosen {
        let line = match (verbose, source) {
            (true, Some(source)) => format!("{name} (determined by {})\n", source.words()),
            _ => format!("{name}\n"),
        };
        std::io::stdout().lock().write_all(line.as_bytes())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Turn string slices into arguments.
    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    /// `default` parses with its options, every other Fossil subcommand exits 69, and
    /// a bad argument is refused.
    #[test]
    fn user_parses_default_and_refuses_the_rest() {
        let parsed = request(&args(&[
            "default",
            "--repository",
            "r",
            "--checkout",
            "c",
            "-v",
            "ann",
        ]))
        .unwrap();
        assert_eq!(
            parsed,
            Request::Default {
                repository: PathBuf::from("r"),
                checkout: "c".into(),
                user: Some("ann".into()),
                verbose: true,
            }
        );
        for name in ["new", "list", "ls", "password", "contact", "capabilities"] {
            let error = request(&args(&[name])).unwrap_err();
            assert!(crate::storage::unsupported(&*error), "{name}");
        }
        for bad in [
            &[][..],
            &["frob"],
            &[
                "default",
                "-v",
                "-v",
                "--repository",
                "r",
                "--checkout",
                "c",
            ],
            &["default", "a", "b", "--repository", "r", "--checkout", "c"],
            &["default", "--force", "--repository", "r", "--checkout", "c"],
        ] {
            assert!(request(&args(bad)).is_err(), "{bad:?}");
        }
    }

    /// The note names the user and its source, and is empty for `--user`.
    #[test]
    fn the_note_names_the_source() {
        assert_eq!(note("ann", None), "");
        assert_eq!(
            note("ann", Some(&UserSource::Environment("USER".into()))),
            "User: ann (from USER)"
        );
        assert_eq!(
            note("ann", Some(&UserSource::Checkout)),
            "User: ann (from local check-out)"
        );
    }
}
