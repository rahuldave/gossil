//! Show the authenticated current recorded checkout identity, and the state of the lock
//! against stock Fossil, without changing either.
//!
//! ## Recommendations
//! Run it in the folder of an opened checkout, or a folder below it, which gives the
//! repository and the checkout through its locator.
use std::{ffi::OsString, io::Write, path::PathBuf};

/// Preserve original admission, serialization and output errors.
type Error = Box<dyn std::error::Error>;
/// Exact bounded command grammar shared by help and usage errors.
const USAGE: &str = "Usage: gossil vcs info [--repository REPO] [--checkout ID]";
/// The selections, from the flags or the locator, with the UTF-8 spelling of the repository.
struct Options {
    /// Supplied repository path, before canonical admission.
    repository: String,
    /// Exact checkout registration selection.
    checkout: String,
}
/// Parse unique selectors, and take each missing one from the locator of the current folder.
/// # Arguments
/// * `args` - Arguments after the info subcommand.
/// # Returns
/// UTF-8 repository and checkout selections.
/// # Errors
/// Reject missing values, duplicate or unsupported options and non-UTF-8 selections,
/// and a missing selection outside a checkout.
fn options(args: &[OsString]) -> Result<Options, Error> {
    let mut repository = None;
    let mut checkout = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--repository" && repository.is_none() {
            repository = Some(
                args.next()
                    .ok_or("--repository requires REPO")?
                    .to_str()
                    .ok_or("repository path must be UTF-8")?
                    .to_owned(),
            );
        } else if arg == "--checkout" && checkout.is_none() {
            checkout = Some(
                args.next()
                    .ok_or("--checkout requires ID")?
                    .to_str()
                    .ok_or("checkout ID must be UTF-8")?
                    .to_owned(),
            );
        } else {
            return Err(USAGE.into());
        }
    }
    let (repository, checkout) =
        crate::vcs_open::infer_selection(repository.map(PathBuf::from), checkout)?;
    Ok(Options {
        // The flag was checked above and the locator holds text, so this never refuses.
        repository: repository
            .to_str()
            .ok_or("repository path must be UTF-8")?
            .to_owned(),
        checkout,
    })
}
/// Admit the existing checkout before writing its five current identity fields and
/// the state of the lock against stock Fossil.
///
/// The admission reads one snapshot and takes no write lock.
/// # Arguments
/// * `args` - Arguments after the info subcommand; standalone help needs no checkout.
/// # Returns
/// Success after writing the complete LF-terminated response.
/// # Errors
/// Retain admission and output errors. An output failure can leave partial stdout.
/// # Panics
/// Panics if called from an already running Tokio runtime.
pub(crate) fn run(args: &[OsString]) -> Result<(), Error> {
    if args.len() == 1 && (args[0] == "--help" || args[0] == "-h") {
        writeln!(std::io::stdout().lock(), "{USAGE}")?;
        return Ok(());
    }
    let options = options(args)?;
    let (view, lock) = tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(crate::vcs_open::retry_locked(
            || async {
                let (mut owner, view) = crate::vcs_open::admit_existing_read(
                    PathBuf::from(&options.repository),
                    options.checkout.clone(),
                )
                .await?;
                let lock = owner.fossil_lock(crate::vcs_open::limits()).await?;
                Ok::<_, Error>((view, lock))
            },
            |error: &Error| crate::vcs_open::is_locked(&**error),
        ))?;
    let root = view
        .registered_root
        .to_str()
        .ok_or("registered root must be UTF-8")?;
    let effective = view.combined_head.as_deref().unwrap_or(&view.shared_head);
    let private = view.combined_head.as_deref().unwrap_or("none");
    let output = format!(
        "repository: {}\nlocal-root: {}\ncheckout: {effective}\nshared-head: {}\nprivate-head: {private}\nfossil-lock: {}\n",
        serde_json::to_string(&options.repository)?,
        serde_json::to_string(root)?,
        view.shared_head,
        lock.word(),
    );
    std::io::stdout().lock().write_all(output.as_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Exact options retain spelling and reject ambiguity before storage admission.
    #[test]
    fn explicit_options() {
        let args = |values: &[&str]| values.iter().map(OsString::from).collect::<Vec<_>>();
        let parsed = options(&args(&[
            "--checkout",
            "work",
            "--repository",
            "../alias.db",
        ]))
        .unwrap();
        assert_eq!(parsed.repository, "../alias.db");
        assert_eq!(parsed.checkout, "work");
        assert!(options(&args(&["--repository", "repo", "--checkout", ""])).is_ok());
        for values in [
            vec![],
            vec!["--repository"],
            vec!["--checkout"],
            vec!["--repository", "repo"],
            vec!["--checkout", "work"],
            vec!["--repository", "repo", "--repository", "other"],
            vec!["--checkout", "work", "--checkout", "other"],
            vec!["tip"],
            vec!["--json"],
        ] {
            assert!(options(&args(&values)).is_err());
        }
        use std::os::unix::ffi::OsStringExt;
        for flag in ["--repository", "--checkout"] {
            let error = options(&[OsString::from(flag), OsString::from_vec(vec![0xff])])
                .err()
                .unwrap();
            assert!(error.to_string().contains("UTF-8"));
        }
    }
}
