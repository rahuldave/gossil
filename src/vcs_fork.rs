//! `gos v fork`: start a branch at a version and open a new working copy of it in a folder.
//!
//! The fork finds the SQLite file and the working copy where it runs from the locator of
//! the current folder. It refuses `.git` at the root of that working copy or of DIR with
//! exit 78, before any write. When DIR is missing, it creates only the last part of the
//! path. When it fails before the registration commits, it removes a DIR that it created.
//!
//! Then it works in the three steps of `open`. One write transaction registers the new
//! working copy and writes the first check-in of the branch. The fork then publishes the
//! locator, and the update of `open` moves the new working copy to that check-in.
//!
//! ## Recommendations
//! Keep every refusal before the write transaction or inside it, so a refusal writes
//! nothing, and keep the cleanup of DIR to a folder that the command created and that is
//! still empty.
use crate::checkout_locator as locator;
use crate::storage::{
    ClockDate, ForkRequest, LocalOwnerRepository, MaterializeKind, UpdateRequest,
};
use std::ffi::OsString;
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Preserve adapter, storage and filesystem failures through one private result type.
type Error = Box<dyn std::error::Error>;

/// The usage line of `vcs fork`.
pub(crate) const USAGE: &str = "Usage: gossil vcs fork [VERSION] --root DIR --branch NAME [--scope shared] [--checkout ID] [--repository REPO] [--user USER] [--date-override DATE] [--allow-future]";

/// The flags of `fossil open` and `fossil branch new` that the fork refuses with status 69.
const REFUSED: [&str; 14] = [
    "-n",
    "--dry-run",
    "--private",
    "--empty",
    "-f",
    "--force",
    "-k",
    "--keep",
    "--nested",
    "--setmtime",
    "--workdir",
    "--bgcolor",
    "--nosign",
    "--user-override",
];

/// The refusal of `--scope` in a form other than `--scope shared`.
const SCOPE_REFUSED: &str = "gossil: fork takes --scope only as --scope shared, which starts a shared branch; without it the branch is private";

/// The parsed command line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Options {
    /// The version, or `None` for the head of the working copy where the fork runs.
    version: Option<String>,
    /// The folder of the new working copy, as given.
    root: PathBuf,
    /// The name of the new branch.
    branch: String,
    /// The ID of the new working copy, when `--checkout` gives it.
    checkout: Option<String>,
    /// The SQLite file, when `--repository` gives it.
    repository: Option<PathBuf>,
    /// `--scope shared`.
    shared: bool,
    /// The user of the check-in.
    user: Option<String>,
    /// Its date as given.
    date: Option<String>,
    /// `--allow-future`.
    allow_future: bool,
}

/// Parse the arguments of `fork`.
/// # Arguments
/// * `args` - The arguments after `fork`.
/// # Returns
/// The options, or `None` for help.
/// # Errors
/// Refuses a flag that this build lacks and `--scope` in another form (as
/// [`crate::storage::Unsupported`]), an unknown or repeated option, a missing value,
/// a second VERSION, a value that is not UTF-8, and a missing `--root` or `--branch`.
fn options(args: &[OsString]) -> Result<Option<Options>, Error> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok(None);
    }
    let mut options = Options::default();
    let (mut root, mut branch, mut scope) = (None, None, false);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if let Some(flag) = crate::vcs_open::refused_flag(arg, &REFUSED) {
            return Err(Box::new(crate::storage::Unsupported(format!(
                "gossil: fork does not support {flag} in this build"
            ))));
        }
        let text = arg.to_str().ok_or("fork arguments must be UTF-8")?;
        let mut value = |what: &str| -> Result<String, Error> {
            Ok(args
                .next()
                .ok_or(format!("{text} requires {what}"))?
                .to_str()
                .ok_or(format!("the value of {text} must be UTF-8"))?
                .to_owned())
        };
        match text {
            "--root" if root.is_none() => root = Some(PathBuf::from(value("DIR")?)),
            "--branch" if branch.is_none() => branch = Some(value("NAME")?),
            "--checkout" if options.checkout.is_none() => options.checkout = Some(value("ID")?),
            "--repository" if options.repository.is_none() => {
                options.repository = Some(PathBuf::from(value("REPO")?));
            }
            "--user" if options.user.is_none() => {
                let user = value("USER")?;
                if user.is_empty()
                    || user.len() > crate::vcs_open::ACTOR_BYTES
                    || user.contains('\0')
                {
                    return Err("fork user limit".into());
                }
                options.user = Some(user);
            }
            "--date-override" if options.date.is_none() => {
                let date = value("DATE")?;
                if date.is_empty() || date.len() > 64 || date.contains('\0') {
                    return Err("fork date limit".into());
                }
                crate::date_option::resolve(Some(&date), true, crate::date_option::clock())?;
                options.date = Some(date);
            }
            "--allow-future" if !options.allow_future => options.allow_future = true,
            "--scope" if !scope => {
                scope = true;
                if args.next().and_then(|value| value.to_str()) != Some("shared") {
                    return Err(Box::new(crate::storage::Unsupported(SCOPE_REFUSED.into())));
                }
                options.shared = true;
            }
            _ if text.starts_with("--scope=") => {
                return Err(Box::new(crate::storage::Unsupported(SCOPE_REFUSED.into())));
            }
            _ if !text.starts_with('-') && options.version.is_none() => {
                options.version = Some(text.to_owned());
            }
            _ => {
                return Err(
                    format!("unknown, repeated or extra fork argument {text}\n{USAGE}").into(),
                );
            }
        }
    }
    options.root = root.ok_or(format!("fork requires --root DIR\n{USAGE}"))?;
    options.branch = branch.ok_or(format!("fork requires --branch NAME\n{USAGE}"))?;
    Ok(Some(options))
}

/// Refuse a folder whose root holds `.git`, because over a Git worktree the code forks in
/// Git (CBR-09 of the compartment branches amendment).
/// # Arguments
/// * `root` - The folder.
/// * `what` - Which folder it is, for the refusal.
/// # Returns
/// Success when the folder holds no entry `.git`.
/// # Errors
/// Gives an unusable refusal, for which the CLI exits 78, and a failure to read the entry.
fn refuse_git(root: &Path, what: &str) -> Result<(), Error> {
    match std::fs::symlink_metadata(root.join(".git")) {
        Ok(_) => Err(Box::new(crate::storage::StorageError::unusable(format!(
            "fork refuses: {what} {} holds .git. Over a Git worktree the code forks in Git, and Gossil does not fork it; nothing was changed",
            root.display()
        )))),
        // A path that is no folder holds no `.git`; the fork refuses it by its own words.
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}

/// A folder that the fork created, which it removes again when it fails before the
/// registration commits.
#[derive(Debug)]
struct Made {
    /// The canonical path of the folder.
    path: PathBuf,
    /// Its device and inode, so the removal never takes another folder at that path.
    identity: (u64, u64),
}

impl Made {
    /// Remove the folder when it is still the folder that the fork created and it is
    /// empty. Any other state keeps it.
    fn remove(&self) {
        if std::fs::symlink_metadata(&self.path)
            .is_ok_and(|meta| meta.is_dir() && (meta.dev(), meta.ino()) == self.identity)
        {
            // `remove_dir` removes only an empty folder.
            let _ = std::fs::remove_dir(&self.path);
        }
    }
}

/// Find DIR, or create it when it is missing.
///
/// It creates only the last part of the path, with the mode that the umask gives. It
/// refuses a missing parent, and a DIR that exists and is no folder or holds an entry. A
/// fork makes a new tree, and `gos v open --root` opens a folder with entries.
/// # Arguments
/// * `dir` - DIR as the command line gives it.
/// # Returns
/// The canonical folder, and the record of the folder when the fork created it.
/// # Errors
/// Refuses a missing parent, a DIR that is no folder or holds an entry, and failures of the
/// system calls.
fn folder(dir: &Path) -> Result<(PathBuf, Option<Made>), Error> {
    match std::fs::symlink_metadata(dir) {
        Ok(_) => {
            let canonical = std::fs::canonicalize(dir)
                .map_err(|error| format!("fork refuses --root {}: {error}", dir.display()))?;
            if !std::fs::metadata(&canonical)?.is_dir() {
                return Err(format!(
                    "fork refuses --root {}: it exists and is no folder; nothing was changed",
                    dir.display()
                )
                .into());
            }
            // The transaction checks the folder again by descriptor, after the CLI makes
            // `.gossil` in it.
            if let Some(entry) = std::fs::read_dir(&canonical)?.next() {
                let name = entry?.file_name();
                return Err(format!(
                    "fork refuses --root {}: the folder holds {:?}, and a fork takes only a new or empty folder. To open a working copy in a folder with working files, run gos v open --repository REPO --checkout ID --root {} there; nothing was changed",
                    dir.display(),
                    name,
                    dir.display()
                )
                .into());
            }
            Ok((canonical, None))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let name = dir
                .file_name()
                .filter(|name| *name != "." && *name != "..")
                .ok_or_else(|| format!("fork refuses --root {}: no folder name", dir.display()))?;
            let parent = match dir.parent() {
                Some(parent) if !parent.as_os_str().is_empty() => parent,
                _ => Path::new("."),
            };
            let parent = std::fs::canonicalize(parent)
                .ok()
                .filter(|parent| parent.is_dir())
                .ok_or_else(|| {
                    format!(
                        "fork refuses --root {}: its parent folder is missing, and the fork creates only the last part of the path; nothing was changed",
                        dir.display()
                    )
                })?;
            let path = parent.join(name);
            std::fs::create_dir(&path)?;
            let meta = std::fs::symlink_metadata(&path)?;
            Ok((
                path.clone(),
                Some(Made {
                    path,
                    identity: (meta.dev(), meta.ino()),
                }),
            ))
        }
        Err(error) => Err(error.into()),
    }
}

/// What the fork prints when it ends.
struct Forked {
    /// The standard output.
    text: String,
    /// The note of the user, if any.
    user: String,
}

/// Run one fork.
/// # Arguments
/// * `options` - The parsed command line.
/// * `here` - The root of the working copy where the fork runs.
/// # Returns
/// The output.
/// # Errors
/// Gives each refusal of the admission, of the fork and of its update.
async fn fork(options: Options, here: PathBuf) -> Result<Forked, Error> {
    let limits = crate::vcs_open::limits();
    let (repository, origin) = crate::vcs_open::infer_selection(options.repository.clone(), None)?;
    // A DIR that exists and holds `.git` is refused before any write.
    if std::fs::symlink_metadata(&options.root).is_ok() {
        refuse_git(&options.root, "the folder")?;
    }
    let (mut owner, view) = crate::vcs_open::admit_existing(repository.clone(), origin).await?;
    let (user, source) =
        crate::vcs_user::choose(&mut owner, &view, options.user.as_deref()).await?;
    let id = options
        .checkout
        .clone()
        .unwrap_or_else(|| options.branch.clone());
    let date = crate::date_option::resolve(
        options.date.as_deref(),
        options.allow_future,
        crate::date_option::clock(),
    )?;
    let clock = options
        .date
        .as_deref()
        .is_none_or(|date| date == "now")
        .then_some(ClockDate {
            allow_future: options.allow_future,
        });
    // The fork does not carry the unsaved changes of this working copy, and says so.
    let changed: Vec<String> = owner
        .checkout_changes(
            &view.checkout_id,
            false,
            limits,
            crate::vcs_open::tracking_limits(),
        )
        .await?
        .into_iter()
        .filter(|change| change.state != crate::storage::TrackedState::Unchanged)
        .map(|change| change.path)
        .collect();
    if !changed.is_empty() {
        eprintln!(
            "NOTE: the fork does not carry the unsaved changes of this working copy, which keeps them: {}",
            changed.join(", ")
        );
    }
    let (root, made) = folder(&options.root)?;
    let cleanup = |made: &Option<Made>| {
        if let Some(made) = made {
            made.remove();
        }
    };
    let prepared = match prepare(&repository, &view, &id, &root, &here) {
        Ok(prepared) => prepared,
        Err(error) => {
            cleanup(&made);
            return Err(error);
        }
    };
    let (value, prepared, marker) = prepared;
    let request = ForkRequest {
        expected: &view,
        version: options.version.as_deref(),
        name: &options.branch,
        checkout_id: &id,
        id_given: options.checkout.is_some(),
        root: &root,
        shared: options.shared,
        actor: user.as_bytes(),
        date: date.as_bytes(),
        clock,
        tracking: crate::vcs_open::tracking_limits(),
    };
    let outcome = match owner
        .fork_checkout(&view.checkout_id, request, limits)
        .await
    {
        Ok(outcome) => outcome,
        Err(error) => {
            // A refused fork leaves no marker and no folder that it created. Discovery
            // found no marker at DIR, so this command made it.
            drop(prepared);
            let _ = std::fs::remove_dir(&marker);
            cleanup(&made);
            return Err(error.into());
        }
    };
    // The registration and the branch are committed from here on, and the rules of
    // `open` recover them.
    crate::vcs_open::registration_matches(&outcome.view, &value, &root)?;
    prepared.publish()?;
    let mut text = format!("New branch: {}\n", outcome.hash);
    let update = first_update(&mut owner, &outcome.view, &outcome.hash, &options.branch).await?;
    let opened = &update.view;
    text.push_str(&format!(
        "Opened checkout {} at {} (repository {}, head {})\n",
        opened.checkout_id,
        opened.registered_root.display(),
        opened.repository_id,
        opened.head
    ));
    if let Some(project) = &outcome.project {
        text.push_str(&shares(project));
    }
    text.push_str(&crate::vcs_update::update_text(&update, false));
    for note in &outcome.notes {
        text.push_str(&format!("NOTE: {note}\n"));
    }
    Ok(Forked {
        text,
        user: crate::vcs_user::note(&user, source.as_ref()),
    })
}

/// Give the line that says that the new working copy shares the Gest project.
/// # Arguments
/// * `project` - The Gest ID of the project.
/// # Returns
/// The line, with the short ID that `gos i init` prints.
fn shares(project: &str) -> String {
    let short = project.get(..8).unwrap_or(project);
    format!("The new working copy shares the Gest project {short}.\n")
}

/// Check DIR against the working copies and the locators, and prepare the locator of the
/// new working copy before the write transaction.
/// # Arguments
/// * `repository` - The SQLite file.
/// * `view` - The working copy where the fork runs.
/// * `id` - The ID of the new working copy.
/// * `root` - The canonical DIR.
/// * `here` - The root of the working copy where the fork runs.
/// # Returns
/// The locator, its prepared bytes and the path of the `.gossil` folder.
/// # Errors
/// Refuses `.git` at DIR, a DIR that a `.gossil` folder holds or that holds one at its
/// root, and the failures of the locator.
fn prepare(
    repository: &Path,
    view: &crate::storage::CheckoutView,
    id: &str,
    root: &Path,
    here: &Path,
) -> Result<(locator::Locator, locator::Prepared, PathBuf), Error> {
    refuse_git(root, "the folder")?;
    if root.starts_with(here) || here.starts_with(root) {
        return Err(format!(
            "fork refuses --root {}: it overlaps the working copy {} where the fork runs; nothing was changed",
            root.display(),
            here.display()
        )
        .into());
    }
    if let Some((found, _)) = crate::vcs_open::marker(root)? {
        return Err(format!(
            "fork refuses --root {}: the working copy at {} holds it; nothing was changed",
            root.display(),
            found.display()
        )
        .into());
    }
    let repository = std::fs::canonicalize(repository)?;
    let value = locator::Locator::new(&repository, view.repository_id.clone(), id.to_owned())?;
    let marker = root.join(".gossil");
    locator::prepare_directory(&marker)?;
    let prepared = kept_or_removed(&marker, locator::Prepared::new(&marker, &value))?;
    Ok((value, prepared, marker))
}

/// Keep the prepared locator, or remove the `.gossil` folder that the fork made for it
/// when the preparation failed.
/// # Arguments
/// * `marker` - The `.gossil` folder that the fork made.
/// * `prepared` - The result of the preparation.
/// # Returns
/// The prepared locator.
/// # Errors
/// Gives the failure of the preparation, after the removal of the empty folder.
fn kept_or_removed<T, E: Into<Error>>(marker: &Path, prepared: Result<T, E>) -> Result<T, Error> {
    match prepared {
        Ok(prepared) => Ok(prepared),
        Err(error) => {
            let _ = std::fs::remove_dir(marker);
            Err(error.into())
        }
    }
}

/// Move the new working copy from the shared root to the first check-in of the branch,
/// with the update of `open`.
/// # Arguments
/// * `owner` - The repository.
/// * `view` - The new working copy at the shared root.
/// * `hash` - The first check-in.
/// * `branch` - The name of the branch, which the note of a failure names.
/// # Returns
/// The update.
/// # Errors
/// Gives the refusal of the update, then a note that names `gos v update NAME`.
async fn first_update(
    owner: &mut LocalOwnerRepository,
    view: &crate::storage::CheckoutView,
    hash: &str,
    branch: &str,
) -> Result<crate::storage::UpdateOutcome, Error> {
    let planned = std::sync::Mutex::new(None::<String>);
    let outcome = owner
        .update_checkout(
            &view.checkout_id,
            UpdateRequest {
                expected: view,
                version: Some(hash),
                kind: MaterializeKind::Open,
                dry_run: false,
                command: "fork",
                compartment: None,
                planned: &planned,
            },
            crate::vcs_open::limits(),
            crate::vcs_open::tracking_limits(),
        )
        .await;
    noted(outcome, branch, &view.checkout_id, &view.registered_root)
}

/// A `Stopped` holds the refusal of the update of a fork, after the transaction of the fork
/// committed the branch and the working copy.
///
/// Its text is the refusal of the update, then the note that names `gos v update NAME`.
/// Its source is the refusal of the update, so the exit status is that of the update.
#[derive(Debug)]
struct Stopped {
    /// The text that the command prints.
    text: String,
    /// The refusal of the update.
    source: Error,
}

impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

impl std::error::Error for Stopped {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.source.as_ref())
    }
}

/// Change the closing words of a refusal of the update that say that nothing was changed
/// into words about the update alone, because the branch and the working copy stay.
/// # Arguments
/// * `text` - The refusal of the update.
/// # Returns
/// The refusal, with those words changed when it ends with them.
fn qualified(text: &str) -> String {
    let text = text.trim_end();
    for (old, new) in [
        (
            "Nothing was changed.",
            "The update changed nothing in that folder.",
        ),
        (
            "Nothing was changed",
            "The update changed nothing in that folder",
        ),
        (
            "nothing was changed",
            "the update changed nothing in that folder",
        ),
    ] {
        if let Some(head) = text.strip_suffix(old) {
            return format!("{head}{new}");
        }
    }
    text.to_owned()
}

/// Give the outcome of the update of a fork. A failure gives the refusal of the update and
/// then the note that names `gos v update NAME`, because the branch and the working copy
/// stay.
/// # Arguments
/// * `outcome` - The outcome of the update.
/// * `branch` - NAME.
/// * `id` - The ID of the new working copy.
/// * `root` - Its folder.
/// # Returns
/// The outcome of the update.
/// # Errors
/// Gives a [`Stopped`] whose source is the failure of the update.
fn noted<T, E: Into<Error>>(
    outcome: Result<T, E>,
    branch: &str,
    id: &str,
    root: &Path,
) -> Result<T, Error> {
    outcome.map_err(|error| {
        let source: Error = error.into();
        let text = format!(
            "{}\ngossil: the fork made the branch {branch} and opened checkout {id} at {}, at the shared root, and its update failed; fix the cause and run gos v update {branch} in that folder",
            qualified(&source.to_string()),
            root.display()
        );
        Box::new(Stopped { text, source }) as Error
    })
}

/// Run `fork`.
/// # Arguments
/// * `args` - The arguments after `fork`.
/// # Returns
/// Success after the output.
/// # Errors
/// Gives the refusals of the parser, the admission, the fork and its update, and output
/// failures.
/// # Panics
/// Panics if called from an already running Tokio runtime.
pub(crate) fn run(args: &[OsString]) -> Result<(), Error> {
    let Some(options) = options(args)? else {
        writeln!(std::io::stdout().lock(), "{USAGE}")?;
        return Ok(());
    };
    // The root of the working copy where the fork runs; `.git` there is refused before
    // the admission, which may finish an interrupted update.
    let cwd = std::fs::canonicalize(std::env::current_dir()?)?;
    let here = match crate::vcs_open::marker(&cwd)? {
        Some((root, _)) => root,
        None => cwd,
    };
    refuse_git(&here, "the working copy")?;
    let forked = tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(fork(options, here))?;
    let mut out = std::io::stdout().lock();
    out.write_all(forked.text.as_bytes())?;
    if !forked.user.is_empty() {
        writeln!(out, "{}", forked.user)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    //! Check the grammar without a repository.
    use super::*;

    /// Turn string slices into arguments.
    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    /// The options parse in any order, and the refusals name what is wrong.
    #[test]
    fn options_parse_and_refuse() {
        let parsed = options(&args(&[
            "A1",
            "--root",
            "../r",
            "--branch",
            "roses",
            "--scope",
            "shared",
            "--checkout",
            "r",
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(parsed.version.as_deref(), Some("A1"));
        assert_eq!(parsed.root, PathBuf::from("../r"));
        assert_eq!(parsed.branch, "roses");
        assert!(parsed.shared);
        assert_eq!(parsed.checkout.as_deref(), Some("r"));
        assert!(options(&args(&["--help"])).unwrap().is_none());
        for (line, words) in [
            (&["--branch", "b"][..], "requires --root"),
            (&["--root", "d"][..], "requires --branch"),
            (
                &["a", "b", "--root", "d", "--branch", "x"][..],
                "extra fork argument b",
            ),
            (
                &["--root", "d", "--root", "e", "--branch", "x"][..],
                "--root",
            ),
            (&["--root"][..], "--root requires DIR"),
        ] {
            let error = options(&args(line)).unwrap_err().to_string();
            assert!(error.contains(words), "{line:?}: {error}");
            assert!(!crate::storage::unsupported(
                &*options(&args(line)).unwrap_err()
            ));
        }
        for line in [
            &["--root", "d", "--branch", "x", "--scope", "private"][..],
            &["--root", "d", "--branch", "x", "--scope=shared"][..],
            &["--root", "d", "--branch", "x", "--dry-run"][..],
            &["--root", "d", "--branch", "x", "-n"][..],
        ] {
            assert!(
                crate::storage::unsupported(&*options(&args(line)).unwrap_err()),
                "{line:?}"
            );
        }
    }

    /// The options of the user, the date and the SQLite file parse, and a value past its
    /// limit is refused.
    #[test]
    fn the_user_the_date_and_the_repository_parse() {
        let parsed = options(&args(&[
            "--root",
            "d",
            "--branch",
            "x",
            "--repository",
            "r.gossil",
            "--user",
            "me",
            "--date-override",
            "2026-12-01T09:00:00",
            "--allow-future",
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(parsed.repository, Some(PathBuf::from("r.gossil")));
        assert_eq!(parsed.user.as_deref(), Some("me"));
        assert_eq!(parsed.date.as_deref(), Some("2026-12-01T09:00:00"));
        assert!(parsed.allow_future);
        for (line, words) in [
            (
                &["--root", "d", "--branch", "x", "--user", ""][..],
                "user limit",
            ),
            (
                &["--root", "d", "--branch", "x", "--date-override", ""][..],
                "date limit",
            ),
        ] {
            let error = options(&args(line)).unwrap_err().to_string();
            assert!(error.contains(words), "{line:?}: {error}");
        }
    }

    /// A failed preparation removes the empty `.gossil` folder of the fork, and a kept one
    /// stays.
    #[test]
    fn a_failed_preparation_removes_the_folder_of_the_locator() {
        let temp = tempfile::tempdir().unwrap();
        let marker = temp.path().join(".gossil");
        std::fs::create_dir(&marker).unwrap();
        assert_eq!(kept_or_removed::<_, Error>(&marker, Ok(7)).unwrap(), 7);
        assert!(marker.is_dir());
        let error = kept_or_removed::<(), _>(&marker, Err(std::io::Error::other("refused")));
        assert_eq!(error.unwrap_err().to_string(), "refused");
        assert!(!marker.exists());
    }

    /// A failed update gives its refusal, with the words that nothing was changed turned
    /// into words about the update alone, and then the note that names `gos v update NAME`, as "When a fork
    /// stops" of `docs/cli.md` says. Its source keeps the exit status of the update. A
    /// passed update gives its outcome.
    #[test]
    fn a_failed_update_names_the_update_that_finishes_it() {
        let root = Path::new("/demo/roses");
        assert_eq!(noted::<_, Error>(Ok(3), "b", "b", root).unwrap(), 3);
        let error = noted::<(), _>(
            Err(crate::storage::StorageError::unusable(
                "untracked entries are in the way of the version:\nx\nMove each one aside, then run the command again. Nothing was changed.",
            )),
            "roses",
            "roses-id",
            root,
        )
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "untracked entries are in the way of the version:\nx\nMove each one aside, then run the command again. The update changed nothing in that folder.\ngossil: the fork made the branch roses and opened checkout roses-id at /demo/roses, at the shared root, and its update failed; fix the cause and run gos v update roses in that folder"
        );
        assert!(crate::storage::unusable(&*error));
        let plain = noted::<(), _>(Err(std::io::Error::other("in the way")), "b", "b", root);
        assert!(
            plain
                .unwrap_err()
                .to_string()
                .starts_with("in the way\ngossil: the fork made the branch b")
        );
    }

    /// Each form of the words that nothing was changed becomes words about the update
    /// alone, and other words stay.
    #[test]
    fn the_words_that_nothing_was_changed_are_said_of_the_update() {
        assert_eq!(
            qualified("a. Nothing was changed."),
            "a. The update changed nothing in that folder."
        );
        assert_eq!(
            qualified("a. Nothing was changed\n"),
            "a. The update changed nothing in that folder"
        );
        assert_eq!(
            qualified("a; nothing was changed"),
            "a; the update changed nothing in that folder"
        );
        assert_eq!(qualified("disk full"), "disk full");
    }

    /// The line of the project names the short ID that `gos i init` prints.
    #[test]
    fn the_line_of_the_project_names_its_short_id() {
        assert_eq!(
            shares("abcdefghijkl"),
            "The new working copy shares the Gest project abcdefgh.\n"
        );
        assert_eq!(
            shares("abc"),
            "The new working copy shares the Gest project abc.\n"
        );
    }

    /// A missing DIR is created only when its parent exists, and the removal takes only
    /// the empty folder that the fork made.
    #[test]
    fn a_missing_folder_is_created_and_removed_only_while_empty() {
        let temp = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(temp.path()).unwrap();
        let error = folder(&base.join("no/such")).unwrap_err().to_string();
        assert!(error.contains("parent folder is missing"), "{error}");
        assert!(!base.join("no").exists());
        let (path, made) = folder(&base.join("new")).unwrap();
        assert_eq!(path, base.join("new"));
        let made = made.unwrap();
        std::fs::write(path.join("kept"), b"x").unwrap();
        made.remove();
        assert!(path.join("kept").exists());
        std::fs::remove_file(path.join("kept")).unwrap();
        made.remove();
        assert!(!path.exists());
        // Another folder at the same path is kept.
        std::fs::create_dir(&path).unwrap();
        let other = Made {
            path: path.clone(),
            identity: (0, 0),
        };
        other.remove();
        assert!(path.exists());
        let (again, made) = folder(&path).unwrap();
        assert_eq!(again, path);
        assert!(made.is_none());
        std::fs::write(base.join("file"), b"x").unwrap();
        let error = folder(&base.join("file")).unwrap_err().to_string();
        assert!(error.contains("no folder"), "{error}");
    }
}
