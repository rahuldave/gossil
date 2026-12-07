//! Close a checkout with `close`, as `fossil close` does.
//!
//! In the folder of the checkout, close refuses an edit, a pending addition or
//! removal, a missing file and a change of scope, unless `-f` or `--force` is given.
//! It then deletes every row of the checkout, and removes the locator and the
//! `.gossil` folder when that folder is empty. The working files stay.
//!
//! From any other folder, close removes a checkout whose folder is gone, moved or
//! made again, and needs `--force`, because it cannot check the files.
use crate::storage::{CloseRequest, LocalOwnerRepository, TrackedState};
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Preserve adapter, storage and filesystem failures through one private result type.
type Error = Box<dyn std::error::Error>;

/// The usage line of `vcs close`.
const USAGE: &str = "Usage: gossil vcs close --repository PATH --checkout ID [-f|--force]";

/// The refusal of a checkout with a change, in Fossil's words.
const UNSAVED: &str = "there are unsaved changes in the current check-out";

/// The parsed command line.
#[derive(Clone)]
struct Options {
    /// The repository.
    repository: PathBuf,
    /// The checkout to close.
    checkout: String,
    /// Close with a change, or close a checkout whose folder is gone.
    force: bool,
}

/// Parse the command line.
/// # Arguments
/// * `args` - The arguments after `close`.
/// # Returns
/// The options.
/// # Errors
/// Refuses a missing or repeated option and every other argument.
fn options(args: &[OsString]) -> Result<Options, Error> {
    let mut repository = None;
    let mut checkout = None;
    let mut force = false;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--repository" && repository.is_none() {
            repository = Some(PathBuf::from(
                args.next().ok_or("--repository requires PATH")?,
            ));
        } else if arg == "--checkout" && checkout.is_none() {
            checkout = Some(
                args.next()
                    .ok_or("--checkout requires ID")?
                    .to_str()
                    .ok_or("checkout ID must be UTF-8")?
                    .to_owned(),
            );
        } else if (arg == "-f" || arg == "--force") && !force {
            force = true;
        } else {
            return Err(USAGE.into());
        }
    }
    Ok(Options {
        repository: repository.ok_or("close requires --repository PATH")?,
        checkout: checkout.ok_or("close requires --checkout ID")?,
        force,
    })
}

/// Say whether the current folder is the checkout to close, by its locator.
/// # Arguments
/// * `options` - The command line.
/// # Returns
/// The root of the locator, when it names this repository and checkout.
/// # Errors
/// Gives the failures of reading the folder and the locator.
fn here(options: &Options) -> Result<Option<PathBuf>, Error> {
    let cwd = std::fs::canonicalize(std::env::current_dir()?)?;
    let repository = std::fs::canonicalize(&options.repository)?;
    Ok(match crate::vcs_open::marker(&cwd)? {
        Some((root, Some(value)))
            if value.checkout_id == options.checkout && value.path()? == repository =>
        {
            Some(root)
        }
        _ => None,
    })
}

/// Close the checkout from its own folder, after the check for changes.
/// # Arguments
/// * `options` - The command line.
/// # Returns
/// The root of the closed checkout.
/// # Errors
/// Refuses a change without `--force`, and gives every failure of the admission and
/// of the close.
async fn close_here(options: Options) -> Result<PathBuf, Error> {
    // Admission finishes an update that a crash interrupted, as each write does.
    let (mut owner, view) =
        crate::vcs_open::admit_existing(options.repository, options.checkout).await?;
    if !options.force {
        let changes = owner
            .checkout_changes(
                &view.checkout_id,
                false,
                crate::vcs_open::limits(),
                crate::vcs_open::tracking_limits(),
            )
            .await?;
        let moves = owner
            .scope_moves(
                &view.checkout_id,
                crate::vcs_open::limits(),
                crate::vcs_open::tracking_limits(),
            )
            .await?;
        if changes
            .iter()
            .any(|change| change.state != TrackedState::Unchanged)
            || !moves.is_empty()
        {
            return Err(UNSAVED.into());
        }
    }
    let request = CloseRequest {
        expected: Some(&view),
        force: options.force,
    };
    Ok(owner
        .close_checkout(&view.checkout_id, request, crate::vcs_open::limits())
        .await?)
}

/// Close a checkout whose folder is gone, from any folder.
/// # Arguments
/// * `options` - The command line.
/// # Returns
/// The registered root of the closed checkout.
/// # Errors
/// Gives every failure of the admission and of the close.
async fn close_elsewhere(options: Options) -> Result<PathBuf, Error> {
    let repository = std::fs::canonicalize(&options.repository)?;
    let mut owner = LocalOwnerRepository::open(&repository, crate::vcs_open::limits()).await?;
    let request = CloseRequest {
        expected: None,
        force: options.force,
    };
    Ok(owner
        .close_checkout(&options.checkout, request, crate::vcs_open::limits())
        .await?)
}

/// Remove the locator of a closed checkout, and its `.gossil` folder when empty.
/// # Arguments
/// * `root` - The folder that holds the locator.
/// # Returns
/// Success after the removal.
/// # Errors
/// Gives a failure to remove the locator, which the folder holds because the close
/// found it there. A folder that still holds other files stays.
fn remove_locator(root: &Path) -> Result<(), Error> {
    let marker = root.join(".gossil");
    if let Err(error) = std::fs::remove_file(marker.join("checkout.json")) {
        return Err(format!(
            "closed checkout, but its locator {} stays: {error}; remove it by hand",
            marker.join("checkout.json").display()
        )
        .into());
    }
    // The folder stays when it holds anything else.
    let _ = std::fs::remove_dir(&marker);
    Ok(())
}

/// Run `close`.
/// # Arguments
/// * `args` - The arguments after the command name.
/// # Returns
/// Success after the output.
/// # Errors
/// Gives the refusals of the parser and of the close, and output failures.
/// # Panics
/// Panics if called from an already running Tokio runtime.
pub(crate) fn run(args: &[OsString]) -> Result<(), Error> {
    let options = options(args)?;
    let local = here(&options)?;
    let attempt = || {
        let options = options.clone();
        let local = local.clone();
        async move {
            match local {
                Some(_) if !options.force => close_here(options).await,
                Some(_) => match close_here(options.clone()).await {
                    // A moved folder of this checkout no longer admits; close it as a
                    // checkout whose folder is gone. When that is refused too, the
                    // folder is still registered, and the first refusal is the cause.
                    Err(first) => close_elsewhere(options).await.map_err(|_| first),
                    done => done,
                },
                None => close_elsewhere(options).await,
            }
        }
    };
    let root = tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(crate::vcs_open::retry_locked(attempt, |error: &Error| {
            crate::vcs_open::is_locked(&**error)
        }))?;
    if let Some(here) = &local {
        remove_locator(here)?;
    }
    let text = match &local {
        Some(here) => format!(
            "Closed checkout {}; its files stay in {}\n",
            options.checkout,
            here.display()
        ),
        None => format!(
            "Closed checkout {}, whose folder {} is gone or moved\n",
            options.checkout,
            root.display()
        ),
    };
    std::io::stdout().lock().write_all(text.as_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    //! Check the grammar without a repository.
    use super::*;

    /// Close takes the repository, the checkout and `-f` or `--force` once each.
    #[test]
    fn close_takes_its_options_once() {
        let args = |list: &[&str]| list.iter().map(OsString::from).collect::<Vec<_>>();
        let parsed = options(&args(&["--repository", "r", "--checkout", "a", "-f"])).unwrap();
        assert!(parsed.force);
        assert_eq!(parsed.checkout, "a");
        let parsed = options(&args(&["--repository", "r", "--checkout", "a"])).unwrap();
        assert!(!parsed.force);
        for bad in [
            &["--repository", "r", "--checkout", "a", "-f", "--force"][..],
            &["--repository", "r"],
            &["--checkout", "a"],
            &["--repository", "r", "--checkout", "a", "x"],
        ] {
            assert!(options(&args(bad)).is_err());
        }
    }
}
