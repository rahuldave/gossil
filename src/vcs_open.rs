//! Open or explicitly register native checkouts through the shared locator.
//!
//! ## Recommendations
//! Use explicit existing repository selection; recover with open, and request first registration
//! with `--root ROOT --checkout ID`. Without `--root`, open never allocates a checkout.
use crate::{
    checkout_locator as locator,
    storage::{AdmissionLimits, CheckoutView, Limits, LocalOwnerRepository, TrackingLimits},
};
use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
};
/// Preserve adapter, storage and filesystem failures through one private result type.
type Error = Box<dyn std::error::Error>;

/// Parsed explicit selections; repository paths retain their native bytes.
struct Options {
    /// Explicit existing database filename with native path bytes preserved.
    repository: PathBuf,
    /// Exact selected UTF-8 checkout registration identity.
    checkout: String,
    /// Explicit registration root, or absence for existing registration discovery.
    root: Option<PathBuf>,
    /// The version that a new checkout updates to, as `fossil open REPO VERSION` does.
    version: Option<String>,
    /// True for `vcs open`, which may bind a moved checkout or repository again.
    rebind: bool,
}

/// The options of `fossil open` that this build refuses with status 69.
const OPEN_REFUSED: [&str; 14] = [
    "--empty",
    "-f",
    "--force",
    "--force-missing",
    "-k",
    "--keep",
    "--nested",
    "--nosync",
    "--proxy",
    "--reopen",
    "--repodir",
    "--setmtime",
    "--verbose",
    "--workdir",
];

/// The usage line of `vcs open`.
const OPEN_USAGE: &str =
    "Usage: gossil vcs open --repository PATH --checkout ID [--root ROOT] [VERSION]";
/// Parse one unambiguous explicit native open command before observing storage.
/// # Arguments
/// * `args` - Open-command arguments after the executable, group and open subcommand.
/// # Returns
/// Explicit repository and checkout selections, with an optional registration root.
/// # Errors
/// Reject missing, duplicate or unknown options, missing values and non-UTF-8 checkout IDs.
fn options(args: &[OsString]) -> Result<Options, Error> {
    let mut repository = None;
    let mut checkout = None;
    let mut root = None;
    let mut version = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if let Some(flag) = refused_flag(arg, &OPEN_REFUSED) {
            return Err(Box::new(crate::storage::Unsupported(format!(
                "gossil: open does not support {flag} in this build"
            ))));
        }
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
        } else if arg == "--root" && root.is_none() {
            root = Some(PathBuf::from(args.next().ok_or("--root requires ROOT")?));
        } else if version.is_none() && !arg.as_encoded_bytes().starts_with(b"-") {
            let name = arg.to_str().ok_or("VERSION must be UTF-8")?;
            // A new working copy shows a version of the code. A point and a task name
            // none, so open refuses them before it registers anything.
            if name.starts_with("point:") || name.starts_with("task:") {
                return Err(format!(
                    "open {name}: a point or a task names no version of the code; open the working copy, then run gos v update point:PREFIX --compartment NAME; nothing was changed"
                )
                .into());
            }
            version = Some(name.to_owned());
        } else {
            return Err(OPEN_USAGE.into());
        }
    }
    Ok(Options {
        repository: repository.ok_or("open requires --repository PATH")?,
        checkout: checkout.ok_or("open requires --checkout ID")?,
        root,
        version,
        rebind: true,
    })
}
/// The largest file, in bytes, that `add` reads and `commit` stores: 2,147,418,109.
///
/// It is the largest file that stock Fossil 2.29 reads back from a repository, 3 bytes
/// under its `MAX_BLOB_SIZE` of 0x7fff0000. `fossil test-integrity` refuses a file of
/// 2,147,418,110 bytes with `out of memory`. It is also the largest decoded content
/// object and the largest artifact of every command.
pub(crate) const FILE_BYTES: u32 = 0x7fff_0000 - 3;
/// The largest stored envelope of one artifact, in bytes: 999,998,976.
///
/// SQLite holds one row of at most 1,000,000,000 bytes, the default `SQLITE_MAX_LENGTH`
/// that Fossil also keeps. The row of a blob holds the envelope, its name, its size
/// and its receipt, so 1,024 bytes are kept for them. A file that does not compress
/// therefore fits up to about 999,700,000 bytes, as in Fossil.
pub(crate) const STORED_BYTES: u64 = 1_000_000_000 - 1024;
/// The size of a file, in bytes, above which `add` and `commit` print a warning:
/// 20,000,000, the default `large-file-size` of Fossil.
///
/// `add` warns for each file that it reads. `commit` warns only for each file whose
/// content differs from the parent check-in.
pub(crate) const LARGE_FILE_BYTES: u64 = 20_000_000;
/// The largest actor of one commit, in bytes: 4,096.
pub(crate) const ACTOR_BYTES: usize = 4096;
/// The most cards and list entries of one artifact: half of [`FILE_BYTES`].
///
/// A card takes at least two bytes, so the byte ceiling of an artifact binds first.
pub(crate) const ARTIFACT_CARDS: usize = FILE_BYTES as usize / 2;

/// Set finite limits for validating supported native history, independent of Gest project policy.
///
/// The ceilings bound one artifact and one row. The two totals are
/// [`crate::storage::UNMETERED`], the total ceiling of a proof, so no command has a
/// ceiling on its whole work, as in Fossil.
/// # Returns
/// Finite native admission limits, independent of Gest project policy, with explicit content and parser ceilings.
pub(crate) fn limits() -> AdmissionLimits {
    AdmissionLimits {
        content: Limits {
            max_stored_bytes: STORED_BYTES,
            max_output_bytes: FILE_BYTES,
            max_total_stored_bytes: crate::storage::UNMETERED,
            max_total_decoded_bytes: crate::storage::UNMETERED,
        },
        parser: crate::artifact::ParseLimits {
            input_bytes: FILE_BYTES as usize,
            cards: ARTIFACT_CARDS,
            owned_bytes: OWNED_RATIO * FILE_BYTES as usize,
            entries: ARTIFACT_CARDS,
        },
    }
}

/// The bytes that the parser owns for each byte of a large manifest, rounded up.
///
/// `parser_owns_less_than_the_ratio` measured 3.3 on a manifest of 20,000 short
/// paths and 2.5 on a cluster of 20,000 cards.
pub(crate) const OWNED_RATIO: usize = 4;

/// Give the one set of tracking ceilings of `add`, `status`, `rm` and `commit`.
/// # Returns
/// As many paths as [`ARTIFACT_CARDS`], paths of at most 4,096 bytes and 128
/// components, a file of at most [`FILE_BYTES`], and a read buffer of 64 KiB. The
/// count of paths lets the ceiling on the manifest bound the tracked set.
pub(crate) fn tracking_limits() -> TrackingLimits {
    TrackingLimits {
        paths: ARTIFACT_CARDS,
        path_bytes: 4096,
        components: 128,
        retained_bytes: u64::from(FILE_BYTES),
        io_buffer_bytes: 65536,
    }
}

/// Give a warning line for each file over [`LARGE_FILE_BYTES`].
///
/// Fossil asks before it commits such a file. Gossil warns on standard error and
/// does not ask.
/// # Arguments
/// * `root` - The registered root of the checkout.
/// * `paths` - The paths, relative to the root, that `add` read or that a commit stored.
/// # Returns
/// One line for each regular file over the size, in the order of `paths`. A path
/// whose status cannot be read gives no line.
pub(crate) fn large_file_warnings(root: &Path, paths: &[&str]) -> Vec<String> {
    paths
        .iter()
        .filter_map(|path| {
            let size = std::fs::symlink_metadata(root.join(path))
                .ok()
                .filter(std::fs::Metadata::is_file)?
                .len();
            (size > LARGE_FILE_BYTES).then(|| {
                format!("warning: the file {path:?} has {size} bytes, more than {LARGE_FILE_BYTES}")
            })
        })
        .collect()
}

/// The text of `SQLITE_BUSY`, which SQLite gives to a command that waited for a lock
/// past its busy timeout.
#[cfg(test)]
pub(crate) const LOCKED: &str = "database is locked";

/// The text of `SQLITE_PROTOCOL`, which SQLite gives when it cannot take a lock of the
/// WAL while another process changes the log. A second attempt can then pass.
#[cfg(test)]
pub(crate) const PROTOCOL: &str = "locking protocol";

/// The primary result code `SQLITE_BUSY`.
const SQLITE_BUSY: i32 = 5;

/// The primary result code `SQLITE_PROTOCOL`.
const SQLITE_PROTOCOL: i32 = 15;

/// Read `--compartment NAME` or `--compartment=NAME` when an argument is that option.
///
/// Every command that takes the option reads it here, so that both forms mean the same in
/// each of them.
/// # Arguments
/// * `command` - The command, for the refusals.
/// * `arg` - The argument.
/// * `rest` - The arguments after it, which give the value of the first form.
/// * `seen` - Whether the command line gave the option before.
/// # Returns
/// `None` when the argument is not the option, or else the name.
/// # Errors
/// Refuses the option twice, and each value that [`compartment_name`] refuses.
pub(crate) fn compartment_option(
    command: &str,
    arg: &OsStr,
    rest: &mut dyn Iterator<Item = &OsString>,
    seen: bool,
) -> Option<Result<String, Error>> {
    let bytes = arg.as_encoded_bytes();
    let attached = if bytes == b"--compartment" {
        None
    } else {
        Some(bytes.strip_prefix(b"--compartment=")?)
    };
    if seen {
        return Some(Err(format!(
            "{command} takes --compartment once: give one name, or main for the code"
        )
        .into()));
    }
    Some(match attached {
        None => compartment_name(command, rest.next().map(OsString::as_os_str)),
        Some(value) => match std::str::from_utf8(value) {
            Ok(text) => compartment_name(command, Some(OsStr::new(text))),
            Err(_) => Err(format!("{command} --compartment NAME must be UTF-8").into()),
        },
    })
}

/// Read the value of `--compartment` of a command, which is `main` for the code or the
/// name of one compartment. Storage resolves the name.
/// # Arguments
/// * `command` - The command, for the refusal.
/// * `value` - The value, or `None` when the arguments ended.
/// # Returns
/// The name.
/// # Errors
/// Refuses a missing value, one that is not UTF-8, an empty one, one with NUL and one
/// over 255 bytes, the most bytes of the name of a compartment.
pub(crate) fn compartment_name(command: &str, value: Option<&OsStr>) -> Result<String, Error> {
    let value = value.ok_or(format!("{command} --compartment requires NAME"))?;
    let name = value
        .to_str()
        .ok_or(format!("{command} --compartment NAME must be UTF-8"))?;
    if name.is_empty() || name.contains('\0') || name.len() > 255 {
        return Err(
            format!("{command} --compartment NAME must have 1 to 255 bytes and no NUL").into(),
        );
    }
    Ok(name.to_owned())
}

/// Give the name of a flag that a command refuses, in its plain form or in Fossil's
/// `--name=value` form.
///
/// The name comes from the raw bytes, so a value that is not UTF-8 is refused by the
/// name of its flag too.
/// # Arguments
/// * `arg` - One argument.
/// * `refused` - The flags that the command refuses.
/// # Returns
/// The refused flag, or `None`.
pub(crate) fn refused_flag<'a>(arg: &OsStr, refused: &[&'a str]) -> Option<&'a str> {
    let bytes = arg.as_encoded_bytes();
    let name = match bytes.iter().position(|byte| *byte == b'=') {
        Some(end) if bytes.starts_with(b"-") => &bytes[..end],
        _ => bytes,
    };
    refused.iter().copied().find(|flag| flag.as_bytes() == name)
}

/// Say whether an error, or any error that caused it, is a lock timeout or a failure
/// of the WAL locking protocol.
///
/// The test reads the result code of the SQLite failure in the chain, and not its
/// text. So the text `locking protocol` in a message, for example in a user path,
/// never counts.
/// # Arguments
/// * `error` - The failure of one attempt.
/// # Returns
/// True when the error or one of its sources is a SQLite failure whose primary result
/// code is `SQLITE_BUSY` (5) or `SQLITE_PROTOCOL` (15).
pub(crate) fn is_locked(error: &(dyn std::error::Error + 'static)) -> bool {
    std::iter::successors(Some(error), |error| error.source()).any(|error| {
        matches!(
            error.downcast_ref::<libsql::Error>(),
            Some(libsql::Error::SqliteFailure(code, _))
                if matches!(code & 0xff, SQLITE_BUSY | SQLITE_PROTOCOL)
        )
    })
}

/// Say whether an error, or any error that caused it, is a failure of the disk.
///
/// The test reads the result code of the SQLite failure in the chain. A failure of the
/// disk has `SQLITE_IOERR` (10) or `SQLITE_FULL` (13), with each of their extended codes.
/// # Arguments
/// * `error` - The failure.
/// # Returns
/// True for a failure of the disk.
pub(crate) fn disk_failure(error: &(dyn std::error::Error + 'static)) -> bool {
    std::iter::successors(Some(error), |error| error.source()).any(|error| {
        matches!(
            error.downcast_ref::<libsql::Error>(),
            Some(libsql::Error::SqliteFailure(code, _)) if matches!(code & 0xff, 10 | 13)
        )
    })
}

/// Say whether a read command that prints as it reads may run again after a failure.
///
/// `cat` and `diff` write each file as they read it. A second attempt after some
/// output would print that output twice, so they try again only while they have
/// printed nothing.
/// # Arguments
/// * `printed` - Whether the attempt wrote any output.
/// * `error` - The failure of the attempt.
/// # Returns
/// True when nothing was printed and the failure is a lock, as [`is_locked`] says.
pub(crate) fn retry_unprinted(printed: bool, error: &(dyn std::error::Error + 'static)) -> bool {
    !printed && is_locked(error)
}

/// Run one attempt of a command, and run it once more after a lock timeout or a
/// failure of the WAL locking protocol.
///
/// A command that writes takes the write lock, so it can wait for that lock past its
/// busy timeout and fail with `database is locked`. That failure rolls back its own transaction,
/// and a second attempt opens the repository again. A command that only reads takes
/// no write lock. In WAL mode it can still meet `database is locked` while SQLite recovers or
/// closes the log of another process, and it then reads once more from the start.
///
/// `vcs add` and `vcs rm` write in one transaction and read the list that they print
/// in five more transactions. So a failure in one of those five comes after the write
/// committed. The second attempt then skips the write and only reads, so rm does not
/// report a path whose row it dropped as not tracked.
///
/// Every command that opens an existing repository runs inside this
/// function, except `vcs open` and `vcs fork`. A first registration of `vcs open` that
/// waits past the timeout has already made the `.gossil` directory, so a second attempt
/// would fail on the incomplete marker. `vcs fork` makes that directory too, and removes
/// it when its transaction refuses, so the fork runs once, as `vcs open` does. `vcs init` makes
/// a new SQLite file, which no other process holds.
/// # Arguments
/// * `attempt` - Opens the repository and runs the command, each time it is called.
/// * `retryable` - Says whether a failure lets the command run once more: a lock
///   timeout.
/// # Returns
/// The result of the first attempt, or of the second one after a retryable failure.
/// # Errors
/// Gives the failure of the first attempt when it is not retryable, and the
/// failure of the second attempt otherwise.
pub(crate) async fn retry_locked<T, E, F, A>(
    mut attempt: A,
    retryable: impl Fn(&E) -> bool,
) -> Result<T, E>
where
    A: FnMut() -> F,
    F: std::future::Future<Output = Result<T, E>>,
{
    match attempt().await {
        Err(failure) if retryable(&failure) => attempt().await,
        result => result,
    }
}
/// Find the repository of a command that needs only the repository.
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
    match marker(&here)? {
        Some((_, Some(value))) => Ok(value.path()?),
        _ => Err(format!(
            "no checkout holds {}, so the command cannot find the repository; give --repository REPO",
            here.display()
        )
        .into()),
    }
}

/// Observe the nearest marker; missing locator remains an incomplete marker, never a default.
/// # Arguments
/// * `root` - Canonical requested root or invocation directory from which ancestor discovery starts.
/// # Returns
/// The nearest marker root and its optional locator, or no marker. A missing locator remains an incomplete marker.
/// # Errors
/// Return traversal I/O failures and reject unsafe markers or invalid locators without ancestor fallback.
pub(crate) fn marker(root: &Path) -> Result<Option<(PathBuf, Option<locator::Locator>)>, Error> {
    for ancestor in root.ancestors() {
        let marker = ancestor.join(".gossil");
        match std::fs::symlink_metadata(&marker) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
            Ok(_) => locator::directory(&marker)?,
        }
        let path = marker.join("checkout.json");
        let value = match std::fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
            Ok(_) => Some(locator::read(&path)?),
        };
        return Ok(Some((ancestor.to_owned(), value)));
    }
    Ok(None)
}
/// Give the refusal of a command that needs a checkout and runs outside of one.
/// # Arguments
/// * `here` - The current folder.
/// # Returns
/// The refusal, which names the folder and `gos v open`.
fn not_in_checkout(here: &Path) -> String {
    format!(
        "no checkout holds {}, because neither it nor a folder above it holds .gossil/checkout.json. Run the command in the folder of a checkout, or open a checkout with gos v open --repository REPO --checkout ID --root .",
        here.display()
    )
}

/// Give the refusal of a checkout whose `.gossil` folder holds no locator.
/// # Arguments
/// * `root` - The folder that holds the `.gossil` folder.
/// # Returns
/// The refusal, which names the folder and the `gos v open` that writes the locator.
fn no_locator(root: &Path) -> String {
    format!(
        "the folder {} has a .gossil folder with no checkout.json; run gos v open --repository REPO --checkout ID in it to write the file again",
        root.display()
    )
}

/// Select the repository and the checkout of a command, as Fossil and Git find them.
///
/// A flag that the command line gives wins. Each missing one comes from the locator
/// `.gossil/checkout.json` of the nearest folder at or above the current folder, which
/// `gos v open` wrote. Admission then compares a given flag with the locator and
/// refuses a conflict, so a flag never selects a checkout other than the one that the
/// folder holds.
/// # Arguments
/// * `repository` - The `--repository` of the command line, if any.
/// * `checkout` - The `--checkout` of the command line, if any.
/// # Returns
/// The repository path and the checkout ID.
/// # Errors
/// Refuses a folder that no checkout holds, and names `gos v open`. Refuses a checkout
/// whose `.gossil` folder holds no locator, and an unsafe or invalid locator.
pub(crate) fn infer_selection(
    repository: Option<PathBuf>,
    checkout: Option<String>,
) -> Result<(PathBuf, String), Error> {
    if let (Some(repository), Some(checkout)) = (&repository, &checkout) {
        return Ok((repository.clone(), checkout.clone()));
    }
    let here = std::fs::canonicalize(std::env::current_dir()?)?;
    match marker(&here)? {
        Some((_, Some(value))) => {
            let repository = match repository {
                Some(repository) => repository,
                None => value.path()?,
            };
            Ok((repository, checkout.unwrap_or(value.checkout_id)))
        }
        Some((root, None)) => Err(no_locator(&root).into()),
        None => Err(not_in_checkout(&here).into()),
    }
}

/// Where the current folder lies in the checkout that holds it.
/// # Returns
/// The root of the checkout and the names of the folders from the root down to the
/// current folder, or `None` when no complete locator holds the current folder.
/// # Errors
/// Refuses a current folder that cannot be read, an unsafe marker, and a folder name
/// that is not UTF-8.
fn here_in_checkout() -> Result<Option<(PathBuf, Vec<String>)>, Error> {
    let here = std::fs::canonicalize(std::env::current_dir()?)?;
    let Some((root, Some(_))) = marker(&here)? else {
        return Ok(None);
    };
    let below = names(here.strip_prefix(&root)?)?;
    Ok(Some((root, below)))
}

/// Split a relative path into the names of its parts.
/// # Arguments
/// * `path` - A path below the root of a checkout.
/// # Returns
/// Each name, in order.
/// # Errors
/// Refuses a name that is not UTF-8.
fn names(path: &Path) -> Result<Vec<String>, Error> {
    path.components()
        .map(|part| {
            part.as_os_str()
                .to_str()
                .map(str::to_owned)
                .ok_or_else(|| Error::from("a folder name of the checkout is not UTF-8"))
        })
        .collect()
}

/// Say whether a name given to a command is a captured path, `.gossil/capture` or a path
/// below it, which names a path of a check-in C from the root.
/// # Arguments
/// * `path` - The name as given.
/// # Returns
/// True for a captured path.
fn captured_name(path: &str) -> bool {
    path == ".gossil/capture" || path.starts_with(".gossil/capture/")
}

/// Turn each path of the command line, relative to the current folder, into the path
/// from the root of the checkout, as Fossil's `file_tree_name` does. A captured path stays
/// as written, from the root.
///
/// In the root of the checkout, a relative path stays as written. Below
/// the root, the command joins the path to the current folder and folds each `.` and
/// `..` by name, without reading the disk. An absolute path must lie in the root.
/// The root itself becomes `.`.
/// # Arguments
/// * `paths` - The paths as the person typed them.
/// # Returns
/// The paths from the root of the checkout, in the same order. Outside a checkout the
/// paths stay as written, and admission then refuses the command.
/// # Errors
/// Refuses a path that leaves the checkout, in the words of `fossil add`, a current
/// folder that cannot be read, and a folder name below the root that is not UTF-8.
pub(crate) fn tree_paths(paths: Vec<String>) -> Result<Vec<String>, Error> {
    if paths.is_empty() {
        return Ok(paths);
    }
    let Some((root, below)) = here_in_checkout()? else {
        return Ok(paths);
    };
    // The names of the root are read only for a path that needs them, so a root that
    // is not UTF-8 keeps each relative path of the root as before.
    let mut root_names: Option<Vec<String>> = None;
    paths
        .into_iter()
        .map(|path| {
            // An empty path would name the current folder, and with it every file below.
            if path.is_empty() {
                return Err(Error::from("an empty path names no file"));
            }
            // A captured path is a path of a check-in C from the root, and no working
            // file, so it does not depend on the current folder.
            if (below.is_empty() && !path.starts_with('/')) || captured_name(&path) {
                return Ok(path);
            }
            if root_names.is_none() {
                root_names = Some(
                    names(&root)?
                        .into_iter()
                        .filter(|name| name != "/")
                        .collect(),
                );
            }
            let root = root_names.as_deref().unwrap_or_default();
            let mut folded: Vec<&str> = Vec::new();
            let start: Vec<&str> = if path.starts_with('/') {
                Vec::new()
            } else {
                root.iter().chain(&below).map(String::as_str).collect()
            };
            for part in start.into_iter().chain(path.split('/')) {
                match part {
                    "" | "." => {}
                    ".." => {
                        folded.pop();
                    }
                    name => folded.push(name),
                }
            }
            let skip = root.len();
            let inside = folded.len() >= skip && root.iter().zip(&folded).all(|(a, b)| a == b);
            if !inside {
                return Err(Error::from(format!("file outside of the checkout: {path}")));
            }
            let tail = folded[skip..].join("/");
            Ok(if tail.is_empty() {
                ".".to_owned()
            } else {
                tail
            })
        })
        .collect()
}

/// Give a path from the root of the checkout as a path from the current folder, as
/// `fossil status` prints it with its setting `relative-paths`.
/// # Arguments
/// * `path` - The path from the root.
/// * `below` - The names of the folders from the root down to the current folder.
/// # Returns
/// The path from the current folder, with `..` for each folder to climb.
pub(crate) fn from_here(path: &str, below: &[String]) -> String {
    let parts: Vec<&str> = path.split('/').collect();
    let common = below
        .iter()
        .zip(&parts)
        .take_while(|(a, b)| a.as_str() == **b)
        .count()
        .min(parts.len().saturating_sub(1));
    let mut out: Vec<&str> = vec![".."; below.len() - common];
    out.extend(&parts[common..]);
    out.join("/")
}

/// The names of the folders from the root of the checkout down to the current folder.
/// # Arguments
/// * `root` - The registered root of the checkout.
/// # Returns
/// The names, or none when the current folder is the root or lies outside it.
pub(crate) fn below_root(root: &Path) -> Vec<String> {
    std::env::current_dir()
        .and_then(std::fs::canonicalize)
        .ok()
        .and_then(|here| here.strip_prefix(root).ok().map(Path::to_owned))
        .and_then(|below| names(&below).ok())
        .unwrap_or_default()
}

/// Native selections observed through the common invocation policy.
struct Selection {
    /// Canonical existing database path.
    repository: PathBuf,
    /// Exact discovered or explicitly requested canonical root.
    selected_root: PathBuf,
    /// Nearest marker and its optional complete assertion.
    found: Option<(PathBuf, Option<locator::Locator>)>,
    /// True when the locator names a repository file that no longer exists, so the
    /// explicit repository may be the same file after a move.
    moved_repository: bool,
}
/// Resolve explicit selections through the one invocation/config/marker policy.
/// No registration, locator publication or database allocation occurs here.
/// # Arguments
/// * `options` - Explicit selectors and optional first registration root.
/// # Returns
/// Canonical selections and the nearest observed marker.
/// # Errors
/// Propagates typed config/locator causes and refuses conflicting selections. The
/// refusal of a Gest `storage.data_dir` that names other storage names the file or
/// the environment variable of the setting.
fn selection(options: &Options) -> Result<Selection, Error> {
    let registration_requested = options.root.is_some();
    let invocation_cwd = std::fs::canonicalize(std::env::current_dir()?)?;
    let requested_root = match &options.root {
        Some(root) => root.clone(),
        None => invocation_cwd.clone(),
    };
    let root = std::fs::canonicalize(&requested_root)?;
    if !root.is_dir() {
        return Err("checkout root is not a directory".into());
    }
    let config = crate::checkout_config::load(&invocation_cwd)?;
    let found = marker(&root)?;
    if registration_requested
        && found
            .as_ref()
            .is_some_and(|(registered_root, _)| registered_root != &root)
    {
        return Err("explicit checkout root differs from discovered registration root".into());
    }
    let selected_root = found.as_ref().map(|(root, _)| root.clone()).unwrap_or(root);
    // Canonicalize an EXISTING repository only: this command never creates a database.
    let repository = std::fs::canonicalize(&options.repository).map_err(|error| -> Error {
        match &found {
            // An I/O error keeps the status that the issue commands give a missing file.
            Some((_, Some(value))) if error.kind() == std::io::ErrorKind::NotFound => {
                std::io::Error::new(
                    error.kind(),
                    format!(
                        "the repository {} is gone; if it moved, run gos v open --repository NEW --checkout {} in this checkout to bind it again",
                        options.repository.display(),
                        value.checkout_id
                    ),
                )
                .into()
            }
            _ => error.into(),
        }
    })?;
    locator::validate_path(&repository)?;
    if let Some(directory) = config.explicit {
        // An explicit config directory is a selection request, even with an explicit CLI path.
        // A configured directory without that database names other storage, so it conflicts too.
        let configured = std::fs::canonicalize(directory.join("gossil.db")).ok();
        if configured.as_ref() != Some(&repository) {
            return Err(format!(
                "configured storage conflicts with explicit repository: the Gest setting storage.data_dir in {} selects {}, which is not {}; remove the setting, or run gos outside the folder that it covers",
                config.source.as_deref().unwrap_or("a Gest setting"),
                directory.display(),
                repository.display()
            )
            .into());
        }
    }
    let mut moved_repository = false;
    if let Some((_, Some(value))) = &found {
        let named = value.path()?;
        if named != repository {
            if std::fs::symlink_metadata(&named).is_ok() {
                return Err(format!(
                    "explicit repository conflicts with checkout locator, which names {}",
                    named.display()
                )
                .into());
            }
            if registration_requested || !options.rebind {
                return Err(format!(
                    "the repository of this checkout was at {}, which is gone; if it moved to {}, run gos v open --repository {} --checkout {} in this checkout to bind it again",
                    named.display(),
                    repository.display(),
                    repository.display(),
                    value.checkout_id
                )
                .into());
            }
            moved_repository = true;
        }
        if options.checkout != value.checkout_id {
            return Err("explicit checkout conflicts with checkout locator".into());
        }
    }
    if registration_requested && found.as_ref().is_some_and(|(_, value)| value.is_none()) {
        return Err("incomplete checkout marker forbids new registration; omit --root for existing registration recovery".into());
    }
    Ok(Selection {
        repository,
        selected_root,
        found,
        moved_repository,
    })
}

/// Admit the complete locator and exact native binding for tracking and recording commands.
/// Missing or incomplete markers require explicit recovery with `vcs open`.
/// # Arguments
/// * `repository` - Explicit existing repository path.
/// * `checkout` - Explicit exact registered identity.
/// # Returns
/// Admitted owner and lean snapshot after complete locator/native binding checks.
/// # Errors
/// Reject conflicting selections, malformed locators, missing markers and native admission errors.
pub(crate) async fn admit_existing(
    repository: PathBuf,
    checkout: String,
) -> Result<(LocalOwnerRepository, CheckoutView), Error> {
    admit(repository, checkout, false, true).await
}

/// Admit the locator and the native binding of a dry run of a write command.
///
/// It opens for writes, as [`admit_existing`] does, but finishes no interrupted
/// update, because a dry run writes no file. It prints the note of a read command
/// instead, and the command then refuses the unfinished checkout.
/// # Arguments
/// * `repository` - Explicit existing repository path.
/// * `checkout` - Explicit exact registered identity.
/// # Returns
/// Admitted owner and lean snapshot after complete locator/native binding checks.
/// # Errors
/// Gives the refusals of [`admit_existing`].
pub(crate) async fn admit_existing_dry(
    repository: PathBuf,
    checkout: String,
) -> Result<(LocalOwnerRepository, CheckoutView), Error> {
    admit(repository, checkout, false, false).await
}

/// Admit the locator and the native binding of a command that only reads.
///
/// It runs the checks of [`admit_existing`] inside the one read snapshot of
/// [`LocalOwnerRepository::open_read_only`]. The owner keeps that snapshot, so the
/// command reads one state of the repository from its open to its end, and takes no
/// write lock. Each write through the owner is refused.
/// # Arguments
/// * `repository` - Explicit existing repository path.
/// * `checkout` - Explicit exact registered identity.
/// # Returns
/// The read-only owner and the checkout view of its snapshot.
/// # Errors
/// Gives the refusals of [`admit_existing`].
pub(crate) async fn admit_existing_read(
    repository: PathBuf,
    checkout: String,
) -> Result<(LocalOwnerRepository, CheckoutView), Error> {
    admit(repository, checkout, true, false).await
}

/// Admit the working copy whose locator holds a folder, by the checks that each command
/// run in that folder makes: the registration of its root, and a locator that names this
/// SQLite file, its repository and that registration.
/// # Arguments
/// * `owner` - The open repository.
/// * `repository` - The SQLite file of `owner`.
/// * `folder` - The folder, made canonical.
/// # Returns
/// The view of the working copy, or `None` when no `.gossil` folder holds the folder.
/// # Errors
/// Refuses a `.gossil` folder with no locator, a locator that cannot be read, a root that
/// the repository does not register, and a locator that differs from the registration.
pub(crate) async fn admitted_working_copy(
    owner: &mut LocalOwnerRepository,
    repository: &Path,
    folder: &Path,
) -> Result<Option<CheckoutView>, Error> {
    let (root, existing) = match marker(folder)? {
        None => return Ok(None),
        Some((root, None)) => return Err(no_locator(&root).into()),
        Some((root, Some(existing))) => (root, existing),
    };
    let view = owner.checkout_view_for_root(&root, limits()).await?;
    let repository = std::fs::canonicalize(repository)?;
    admitted_locator(&repository, &view, &existing.checkout_id, Some(&existing))?;
    Ok(Some(view))
}

/// Admit the locator and the native binding, for writes or for one read snapshot.
///
/// A read prints the note [`ARRIVED`] on standard error when stock Fossil added
/// artifacts since the last write of Gossil, and goes on. A write admits them in its
/// own transaction, as `verify` does, or refuses them.
/// # Arguments
/// * `repository` - Explicit existing repository path.
/// * `checkout` - Explicit exact registered identity.
/// * `read` - Open with [`LocalOwnerRepository::open_read_only`] instead of
///   [`LocalOwnerRepository::open`].
/// * `finish` - Finish an interrupted update, instead of printing a note.
/// # Returns
/// Admitted owner and lean snapshot after complete locator/native binding checks.
/// # Errors
/// Reject conflicting selections, malformed locators, missing markers and native admission errors.
/// The refusal of a missing locator names the current folder and the `vcs open` that
/// makes a checkout there.
async fn admit(
    repository: PathBuf,
    checkout: String,
    read: bool,
    finish: bool,
) -> Result<(LocalOwnerRepository, CheckoutView), Error> {
    let options = Options {
        repository,
        checkout,
        root: None,
        version: None,
        rebind: false,
    };
    let Selection {
        repository,
        selected_root,
        found,
        ..
    } = selection(&options)?;
    let existing = match found {
        Some((_, Some(existing))) => existing,
        Some((root, None)) => return Err(no_locator(&root).into()),
        None => {
            // The folder of the process; a folder that is gone prints as an empty name.
            let here = std::env::current_dir().unwrap_or_default();
            return Err(not_in_checkout(&here).into());
        }
    };
    let mut owner = if read {
        LocalOwnerRepository::open_read_only(&repository, limits()).await?
    } else {
        LocalOwnerRepository::open(&repository, limits()).await?
    };
    let view = owner
        .checkout_view_for_root(&selected_root, limits())
        .await?;
    admitted_locator(&repository, &view, &options.checkout, Some(&existing))?;
    // The next write admits what stock Fossil added since the last write, or refuses
    // it. A read only says so.
    if read && owner.unadmitted_arrivals().await? {
        eprintln!("{ARRIVED}");
    }
    // A read does not prove the public artifacts, so it names a private head that a stock
    // `fossil publish` made public, and leaves the refusal to gos v verify and each write.
    if read && owner.published_private_head(&view.head).await? {
        eprintln!("{}", published_head(&view.head));
    }
    // When another process blocked the wipe of a purge, a read and a dry run say so, and
    // a write tries the wipe again before its own write.
    let access = match (read, finish) {
        (true, _) => Access::Read,
        (false, false) => Access::Dry,
        (false, true) => Access::Write,
    };
    unwiped(&mut owner, access).await?;
    guarded(&mut owner, &repository).await?;
    // An update that a crash or a conflict interrupted is finished by the next
    // command that writes the checkout. A read only says so.
    if owner.unfinished_update(&view.checkout_id).await?.is_some() {
        if !finish {
            eprintln!("{INTERRUPTED}");
        } else {
            // Another command may finish it first. Either way it is finished now.
            owner
                .finish_update(&view.checkout_id, limits(), tracking_limits())
                .await?;
            eprintln!("gossil: finished an update that was interrupted");
        }
    }
    Ok((owner, view))
}

/// How a command opens the SQLite file, for the rule of an unfinished wipe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Access {
    /// A command that only reads, in one read snapshot.
    Read,
    /// A dry run or a plan of a write, which opens for writes and changes nothing.
    Dry,
    /// A command that writes.
    Write,
}

/// Open an existing SQLite file for one command, and apply the rule of an unfinished
/// wipe of a purge.
///
/// Every command that opens an existing SQLite file opens it here, or through
/// [`admit_existing`] and its siblings, which call [`unwiped`]. While the config row
/// `gossil-purge-unwiped` exists, a write tries the wipe again without waiting, and each
/// command prints the note of an unfinished wipe when the wipe stays unfinished.
/// # Arguments
/// * `repository` - The SQLite file.
/// * `limits` - The admission limits of the open checks.
/// * `access` - Whether the command reads, runs dry or writes.
/// # Returns
/// The admitted owner, read-only for [`Access::Read`].
/// # Errors
/// Gives the refusals of the open, and a failed wipe, such as a `VACUUM` on a full disk.
pub(crate) async fn open_owner(
    repository: &Path,
    limits: AdmissionLimits,
    access: Access,
) -> Result<LocalOwnerRepository, crate::storage::StorageError> {
    let mut owner = if access == Access::Read {
        LocalOwnerRepository::open_read_only(repository, limits).await?
    } else {
        LocalOwnerRepository::open(repository, limits).await?
    };
    unwiped(&mut owner, access).await?;
    guarded(&mut owner, repository).await?;
    Ok(owner)
}

/// Print the note of the restore guard while it stands.
///
/// A restore, or a `gos v open` that bound a working copy to another SQLite file, writes
/// the guard, and Gossil then writes nothing public until
/// `gos v backup --restore-done --yes` clears it. Each command that opens an existing
/// SQLite file says so, on standard error, and goes on.
/// # Arguments
/// * `owner` - The owner that the command opened.
/// * `repository` - The SQLite file, which the note names.
/// # Returns
/// Success after the note, or with no guard.
/// # Errors
/// Gives the SQL failure of the read of the guard.
pub(crate) async fn guarded(
    owner: &mut LocalOwnerRepository,
    repository: &Path,
) -> Result<(), crate::storage::StorageError> {
    if let Some(token) = owner.restore_guard().await? {
        let full = std::fs::canonicalize(repository).unwrap_or_else(|_| repository.to_path_buf());
        eprintln!(
            "{}",
            crate::vcs_backup::guard_note(crate::storage::guard_cause(&token), &full)
        );
    }
    Ok(())
}

/// Apply the rule of an unfinished wipe of a purge to an open owner.
///
/// While the config row `gossil-purge-unwiped` exists, a write tries the wipe again
/// without waiting for another process. A read and a dry run, which change nothing,
/// do not. The command prints the note on standard error when the wipe stays
/// unfinished, and goes on. A retry that fails on an error of the disk, which
/// [`disk_failure`] names, prints its cause, and the command goes on while the store
/// stays usable. Each other failure stops the command.
/// # Arguments
/// * `owner` - The owner that the command opened.
/// * `access` - Whether the command reads, runs dry or writes.
/// # Returns
/// Success after the note or the wipe.
/// # Errors
/// Gives the SQL failure of the read of the row, and each failure of the retry that
/// [`disk_failure`] does not name.
pub(crate) async fn unwiped(
    owner: &mut LocalOwnerRepository,
    access: Access,
) -> Result<(), crate::storage::StorageError> {
    if owner.purge_unwiped().await? {
        let finished = if access == Access::Write {
            match owner.finish_purge(false).await {
                Ok(finished) => finished,
                Err(error) if !disk_failure(&error) => return Err(error),
                Err(error) => {
                    eprintln!("gossil: the retry of the wipe of a purge failed: {error}");
                    // The last checkpoint may fail after the row is gone. A store that the
                    // failure poisoned gives the failure itself.
                    let row = owner.purge_unwiped().await.or(Err(error))?;
                    (!row).then_some(true)
                }
            }
        } else {
            None
        };
        if finished != Some(true) {
            eprintln!("{}", crate::vcs_purge::UNWIPED_NOTE);
        }
    }
    Ok(())
}

/// The note of a read whose working copy is at a private check-in that stock Fossil made
/// public.
/// # Arguments
/// * `head` - The hash of the check-in.
/// # Returns
/// The note, which names the check-in and `gos v verify`.
fn published_head(head: &str) -> String {
    format!(
        "NOTE: the working copy is at the check-in {head}, which Gossil wrote private and which is now public, as a stock fossil publish leaves it. gos v verify and each write refuse the SQLite file; run gos v verify to see the recovery."
    )
}

/// The note of a read when stock Fossil added artifacts since the last write.
const ARRIVED: &str = "NOTE: stock Fossil added artifacts since the last write of Gossil. The next gos write admits them as gos v verify does, or refuses them; run gos v verify to check them now.";

/// The note of a read command on a checkout whose last update did not finish.
const INTERRUPTED: &str = "gossil: an update of this checkout was interrupted; run any write command, such as gos v update, to finish it";

/// What `vcs open` did.
struct Opened {
    /// The checkout after the command.
    view: CheckoutView,
    /// The update of a new checkout, when it moved from the shared root.
    update: Option<crate::storage::UpdateOutcome>,
    /// What the command bound again, if anything.
    rebound: Option<&'static str>,
}

/// Admit existing storage and exact root before constructing or publishing any lookup assertion.
///
/// A first registration then updates the new checkout to VERSION, or to the version
/// that plain `update` selects when the repository holds more than its shared root.
/// Without `--root`, a checkout whose folder moved, or whose repository file moved, is
/// bound again.
/// # Arguments
/// * `options` - Explicit repository/checkout selection and optional exact registration root.
/// # Returns
/// The admitted checkout view after required locator publication or recovery, and the
/// update of a new checkout.
/// # Errors
/// Reject selection/configuration conflicts, invalid roots, native admission failures and locator preparation or publication failures.
/// A committed registration survives publication or later output failure; locator errors retain their phase.
async fn open(options: Options) -> Result<Opened, Error> {
    let registration_requested = options.root.is_some();
    let Selection {
        repository,
        selected_root,
        found,
        moved_repository,
    } = selection(&options)?;
    let mut owner = open_owner(&repository, limits(), Access::Write).await?;
    let marker = selected_root.join(".gossil");
    if registration_requested && found.is_none() {
        let id = &options.checkout;
        let (repository_id, _) = owner.initialization_identity().await?;
        // Serialize, bound, privately prepare and sync complete bytes BEFORE database mutation.
        let value = locator::Locator::new(&repository, repository_id, id.clone())?;
        locator::prepare_directory(&marker)?;
        let prepared = locator::Prepared::new(&marker, &value)?;
        let view = match owner.register_checkout(id, &selected_root, limits()).await {
            Ok(view) => view,
            Err(error) => {
                // A refused registration leaves no marker, so that the folder and the
                // folders under it can still be opened. Discovery found no marker here,
                // so this command made it.
                drop(prepared);
                let _ = std::fs::remove_dir(&marker);
                return Err(error.into());
            }
        };
        // The successful API return is the checked commit boundary.
        registration_matches(&view, &value, &selected_root)?;
        prepared.publish()?;
        let update = first_update(&mut owner, &view, options.version.as_deref()).await?;
        return Ok(Opened {
            view,
            update,
            rebound: None,
        });
    }
    if options.version.is_some() {
        return Err(
            "open takes VERSION only with --root, for a new checkout; use gos v update VERSION"
                .into(),
        );
    }
    let existing = found.as_ref().and_then(|(_, existing)| existing.as_ref());
    let mut rebound = None;
    if moved_repository {
        let (repository_id, _) = owner.initialization_identity().await?;
        if existing.is_some_and(|value| value.repository_id != repository_id) {
            return Err(
                "the explicit repository is another repository than the one of this checkout"
                    .into(),
            );
        }
        rebound = Some("repository");
    }
    // Missing locator reconstruction uses exactly one authorized existing registration.
    let view = match owner.checkout_view_for_root(&selected_root, limits()).await {
        Ok(view) => view,
        Err(error) => {
            // A folder that moved, or that a backup restored, has the locator of its
            // checkout and a new root, device or inode. Bind it again, unless the
            // registered folder is still there, which makes this folder a copy.
            let Some(value) = existing else {
                return Err(error.into());
            };
            // The locator of another repository at the same path never takes over a
            // registration of this one.
            let (repository_id, _) = owner.initialization_identity().await?;
            if value.repository_id != repository_id {
                return Err(format!(
                    "the locator of this folder names another repository than {}; nothing was changed",
                    repository.display()
                )
                .into());
            }
            // A folder that is still registered makes this folder a copy, and the
            // rebind refuses it by name.
            rebound = Some(rebound.map_or("folder", |_| "folder and repository"));
            owner
                .rebind_checkout(&value.checkout_id, &selected_root, limits())
                .await?
        }
    };
    let value = admitted_locator(
        &repository,
        &view,
        &options.checkout,
        if moved_repository { None } else { existing },
    )?;
    // Gossil cannot tell a moved SQLite file from an older copy of it, such as a backup,
    // whose path patterns can be older. A folder whose locator is gone can also be bound
    // to such a copy. So each of these binds writes the restore guard once its checks
    // pass and before it writes the locator. A crash between the two leaves the guard,
    // or a locator that names the old path, so the next open binds and guards again.
    if moved_repository || existing.is_none() {
        owner.guard_moved_repository(limits()).await?;
    }
    locator::prepare_directory(&marker)?;
    if moved_repository {
        // The registration did not change; only the path of the repository did.
        locator::Prepared::new(&marker, &value)?.replace()?;
    } else {
        // This path mutates no application state; the registration was already durably committed.
        locator::publish(&marker, &value)?;
    }
    Ok(Opened {
        view,
        update: None,
        rebound,
    })
}

/// Update a new checkout from the shared root, as `fossil open` checks out a version.
///
/// It runs when VERSION is given, or when the repository holds more than its shared
/// root. A refusal leaves the checkout registered at the shared root, and says so.
/// # Arguments
/// * `owner` - The repository.
/// * `view` - The new checkout.
/// * `version` - The version of the command line.
/// # Returns
/// The update, or `None` when the repository holds only its shared root.
/// # Errors
/// Gives the refusal of the update, after a note on standard error.
async fn first_update(
    owner: &mut LocalOwnerRepository,
    view: &CheckoutView,
    version: Option<&str>,
) -> Result<Option<crate::storage::UpdateOutcome>, Error> {
    if version.is_none() && !owner.has_history(limits()).await? {
        return Ok(None);
    }
    let planned = std::sync::Mutex::new(None::<String>);
    let outcome = owner
        .update_checkout(
            &view.checkout_id,
            crate::storage::UpdateRequest {
                expected: view,
                version,
                kind: crate::storage::MaterializeKind::Open,
                dry_run: false,
                command: "open",
                compartment: None,
                planned: &planned,
            },
            limits(),
            tracking_limits(),
        )
        .await;
    match outcome {
        Ok(outcome) => Ok(Some(outcome)),
        Err(error) => {
            eprintln!(
                "gossil: checkout {} is open at the shared root, and its update failed; fix the cause and run gos v update",
                view.checkout_id
            );
            Err(error.into())
        }
    }
}
/// Check returned committed facts against the bounded payload prepared before mutation.
/// # Arguments
/// * `view` - Actual view returned after successful native registration commit.
/// * `value` - Bounded locator assertion prepared before the registration write.
/// * `root` - Exact selected canonical registration root.
/// # Returns
/// Success when committed repository, checkout and root facts match the prepared assertion.
/// # Errors
/// Reject a committed view whose repository, checkout or root differs from the prepared assertion.
pub(crate) fn registration_matches(
    view: &CheckoutView,
    value: &locator::Locator,
    root: &Path,
) -> Result<(), Error> {
    if view.repository_id != value.repository_id
        || view.checkout_id != value.checkout_id
        || view.registered_root != root
    {
        return Err(
            "committed; locator unpublished: admitted registration differs from prepared facts"
                .into(),
        );
    }
    Ok(())
}
/// Reconstruct the unchanged lookup assertion only from an admitted native view and exact selections.
/// # Arguments
/// * `repository` - Actual canonical existing repository filename.
/// * `view` - Authenticated existing native checkout view.
/// * `checkout` - Exact checkout identity selected by the caller.
/// * `existing` - Discovered locator to compare, if one exists.
/// # Returns
/// The validated lookup assertion reconstructed from the admitted view and matching explicit selections.
/// # Errors
/// Reject checkout selection or existing-locator conflicts and any unrepresentable lookup payload.
fn admitted_locator(
    repository: &Path,
    view: &CheckoutView,
    checkout: &str,
    existing: Option<&locator::Locator>,
) -> Result<locator::Locator, Error> {
    if checkout != view.checkout_id {
        return Err("explicit checkout differs from exact-root registration".into());
    }
    let value = locator::Locator::new(
        repository,
        view.repository_id.clone(),
        view.checkout_id.clone(),
    )?;
    if let Some(existing) = existing
        && existing != &value
    {
        return Err("checkout locator differs from admitted native binding".into());
    }
    Ok(value)
}
/// Enter the native adapter using the existing plain argument dispatch convention.
/// # Arguments
/// * `args` - Open-command arguments after executable and group dispatch.
/// # Returns
/// Success after native open and locator completion and writing the checkout receipt to stdout.
/// # Errors
/// Return argument, runtime creation, native open or locator errors. A stdout write failure preserves completed publication.
/// # Panics
/// Panics if called from within an already running Tokio runtime.
pub(crate) fn run(args: &[OsString]) -> Result<(), Error> {
    let options = options(args)?;
    let opened = tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(open(options))?;
    use std::io::Write;
    // After the update of a first open, the head is the check-in that it moved to.
    let view = opened
        .update
        .as_ref()
        .map_or(&opened.view, |update| &update.view);
    let mut text = opened.rebound.map_or_else(String::new, |what| {
        format!(
            "Bound the moved {what} of checkout {} again, at {}\n",
            view.checkout_id,
            view.registered_root.display()
        )
    });
    text.push_str(&format!(
        "Opened checkout {} at {} (repository {}, head {})\n",
        view.checkout_id,
        view.registered_root.display(),
        view.repository_id,
        view.head
    ));
    if let Some(update) = &opened.update {
        text.push_str(&crate::vcs_update::update_text(update, false));
    }
    std::io::stdout().lock().write_all(text.as_bytes())?;
    Ok(())
}

/// Compare actual native admission facts without mutating or fabricating a returned view.
#[cfg(test)]
mod tests {
    use super::*;
    /// A path from the root prints from the current folder with a `..` for each folder
    /// to climb, as `fossil status` prints it, and unchanged in the root.
    #[test]
    fn a_path_prints_from_the_current_folder() {
        let below = |names: &[&str]| {
            names
                .iter()
                .map(|name| (*name).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(from_here("top.txt", &[]), "top.txt");
        assert_eq!(from_here("d/n.txt", &below(&["d"])), "n.txt");
        assert_eq!(from_here("top.txt", &below(&["d"])), "../top.txt");
        assert_eq!(from_here("d/e/m.txt", &below(&["d"])), "e/m.txt");
        assert_eq!(from_here("d/n.txt", &below(&["d", "e"])), "../n.txt");
        assert_eq!(from_here("x/y", &below(&["d", "e"])), "../../x/y");
        // A file whose name equals the current folder keeps its name.
        assert_eq!(from_here("d", &below(&["d"])), "../d");
        assert_eq!(names(Path::new("a/b")).unwrap(), below(&["a", "b"]));
    }
    /// A file of exactly 20,000,000 bytes gives no warning and one byte more gives one.
    /// A directory, a symbolic link and a missing path give none.
    /// # Panics
    /// Panics if a warning is missing or extra.
    #[test]
    fn a_warning_only_above_twenty_million_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for (name, size) in [
            ("at.bin", LARGE_FILE_BYTES),
            ("over.bin", LARGE_FILE_BYTES + 1),
        ] {
            std::fs::File::create(root.join(name))
                .unwrap()
                .set_len(size)
                .unwrap();
        }
        std::fs::create_dir(root.join("dir")).unwrap();
        std::os::unix::fs::symlink("over.bin", root.join("link")).unwrap();
        let paths = ["at.bin", "over.bin", "dir", "link", "missing"];
        assert_eq!(
            large_file_warnings(root, &paths),
            ["warning: the file \"over.bin\" has 20000001 bytes, more than 20000000"]
        );
    }
    /// The ceilings of the CLI agree: `add` reads the file that `commit` stores, the
    /// artifact ceiling is the file ceiling, and the tracked paths are as many as the
    /// cards of one manifest.
    /// # Panics
    /// Panics if two ceilings disagree.
    #[test]
    fn ceilings_of_add_and_commit_agree() {
        let (admission, tracking) = (limits(), tracking_limits());
        assert_eq!(admission.content.max_output_bytes, 2_147_418_109);
        assert_eq!(admission.content.max_stored_bytes, 999_998_976);
        assert_eq!(
            tracking.retained_bytes,
            u64::from(admission.content.max_output_bytes)
        );
        assert_eq!(
            admission.parser.input_bytes,
            admission.content.max_output_bytes as usize
        );
        assert_eq!(admission.parser.cards, 1_073_709_054);
        assert_eq!(admission.parser.entries, admission.parser.cards);
        assert_eq!(tracking.paths, admission.parser.cards);
        assert_eq!(
            admission.parser.owned_bytes,
            OWNED_RATIO * admission.parser.input_bytes
        );
        assert_eq!(
            (
                admission.content.max_total_stored_bytes,
                admission.content.max_total_decoded_bytes
            ),
            (crate::storage::UNMETERED, crate::storage::UNMETERED)
        );
    }

    /// Run the retry once after a lock timeout, never after another failure, and
    /// never a third time.
    /// # Panics
    /// Panics if the count of attempts or a result differs.
    #[tokio::test]
    async fn a_lock_timeout_is_retried_once() {
        let locked = || -> Error {
            Box::new(crate::storage::StorageError::from(
                libsql::Error::SqliteFailure(5, LOCKED.into()),
            ))
        };
        let retryable = |error: &Error| is_locked(&**error);
        for (failures, attempts, passed) in [(0, 1, true), (1, 2, true), (2, 2, false)] {
            let mut count = 0;
            let result: Result<(), Error> = retry_locked(
                || {
                    count += 1;
                    let fail = count <= failures;
                    async move { if fail { Err(locked()) } else { Ok(()) } }
                },
                retryable,
            )
            .await;
            assert_eq!((count, result.is_ok()), (attempts, passed));
        }
        let mut count = 0;
        let result: Result<(), Error> = retry_locked(
            || {
                count += 1;
                async { Err("tracking path limit".into()) }
            },
            retryable,
        )
        .await;
        assert_eq!(
            (count, result.unwrap_err().to_string().as_str()),
            (1, "tracking path limit")
        );
        // A cause with the code of a lock counts too, an extended code as well.
        for code in [5, 15, 261, 517] {
            let wrapped = std::io::Error::other(crate::storage::StorageError::from(
                libsql::Error::SqliteFailure(code, "any text".into()),
            ));
            assert!(is_locked(&wrapped), "{code}");
        }
        assert!(!is_locked(&std::io::Error::other("other")));
        // The text of a lock without its code does not count, so a user path such as
        // `locking protocol` in a refusal is not retried.
        for text in [LOCKED, PROTOCOL] {
            assert!(!is_locked(&std::io::Error::other(format!(
                "no such path {text:?}"
            ))));
        }
        // Another SQLite failure does not count, whatever its text.
        let other =
            crate::storage::StorageError::from(libsql::Error::SqliteFailure(1, LOCKED.into()));
        assert!(!is_locked(&other));
    }

    /// Only a failure of the disk lets a write go on after a failed retry of a wipe. A
    /// lock timeout, `SQLITE_CORRUPT`, `SQLITE_NOTADB` and any other failure stop it.
    /// # Panics
    /// Panics if a code is taken for the wrong kind.
    #[test]
    fn only_a_failure_of_the_disk_lets_a_write_go_on() {
        let sqlite = |code| {
            std::io::Error::other(crate::storage::StorageError::from(
                libsql::Error::SqliteFailure(code, "any text".into()),
            ))
        };
        for code in [10, 13, 266, 778] {
            assert!(disk_failure(&sqlite(code)), "{code}");
        }
        for code in [5, 11, 15, 26, 517] {
            assert!(!disk_failure(&sqlite(code)), "{code}");
        }
        assert!(!disk_failure(&std::io::Error::other("store poisoned")));
    }

    /// `cat` and `diff` run again after a lock only while they have printed nothing.
    /// # Panics
    /// Panics if a printed attempt or another failure would run again.
    #[test]
    fn a_read_that_printed_is_not_retried() {
        let locked =
            crate::storage::StorageError::from(libsql::Error::SqliteFailure(5, LOCKED.into()));
        assert!(retry_unprinted(false, &locked));
        assert!(!retry_unprinted(true, &locked));
        let other = std::io::Error::other("other");
        assert!(!retry_unprinted(false, &other));
        assert!(!retry_unprinted(true, &other));
    }

    /// The parser owns less than [`OWNED_RATIO`] bytes for each byte of a large
    /// manifest of short paths, and of a large cluster, and admits more than the old
    /// ceiling of 16,384 cards.
    /// # Panics
    /// Panics if a parse fails, or if it owns more than the ratio.
    #[tokio::test]
    async fn parser_owns_less_than_the_ratio() {
        struct Dates;
        impl crate::artifact::DateProvider for Dates {
            async fn julianday(
                &self,
                date: Option<&[u8]>,
            ) -> Result<Option<f64>, crate::artifact::DateProviderError> {
                Ok(date.map(|_| 2_461_000.5))
            }
        }
        let sealed = |mut input: Vec<u8>| {
            let checksum = crate::artifact_checksum::md5(&input);
            input.extend_from_slice(b"Z ");
            for byte in checksum {
                input.extend_from_slice(format!("{byte:02x}").as_bytes());
            }
            input.push(b'\n');
            input
        };
        let mut manifest = b"C save\nD 2026-11-20T00:00:00.000\n".to_vec();
        for index in 0..20_000 {
            manifest.extend_from_slice(
                format!("F d{:03}/f{index:05}.txt {index:064x}\n", index / 100).as_bytes(),
            );
        }
        manifest.extend_from_slice(b"U tester\n");
        let mut cluster = Vec::new();
        for index in 0..20_000 {
            cluster.extend_from_slice(format!("M {index:040x}\n").as_bytes());
        }
        // A cluster has no date card, so the provider gives no date for it.
        assert_eq!(
            crate::artifact::DateProvider::julianday(&Dates, None)
                .await
                .unwrap(),
            None
        );
        for (input, cards) in [(sealed(manifest), 20_004), (sealed(cluster), 20_001)] {
            let (_, usage) =
                crate::artifact::parse_artifact_with_usage(&input, limits().parser, &Dates)
                    .await
                    .unwrap();
            assert_eq!(usage.cards, cards);
            assert!(usage.owned_bytes < OWNED_RATIO * input.len());
        }
    }
    /// A real registered checkout remains unchanged while each caller/payload mismatch is rejected.
    #[tokio::test]
    /// # Panics
    /// Panics if fixture setup fails or an asserted identity, failure phase, cause or preserved-state result differs.
    async fn admitted_fact_helpers_refuse_identity_root_and_locator_mismatch() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        let other = temp.path().join("other");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&other).unwrap();
        let root = root.canonicalize().unwrap();
        let repository = temp.path().join("gossil.db");
        let bounds = limits();
        let mut owner = LocalOwnerRepository::initialize(
            &repository,
            crate::storage::InitializeOptions {
                repository_id: "0123456789abcdef0123456789abcdef01234567",
                owner_id: "native-helper-owner",
                date: "2026-11-20 12:34:56",
                user: b"native owner",
                password: "secret",
                sha1: false,
                content_limits: bounds.content,
                parse_limits: bounds.parser,
            },
        )
        .await
        .unwrap();
        let view = owner
            .register_checkout("native", &root, bounds)
            .await
            .unwrap();
        let repository = repository.canonicalize().unwrap();
        let value = admitted_locator(&repository, &view, "native", None).unwrap();
        assert!(registration_matches(&view, &value, &root).is_ok());
        assert_eq!(
            admitted_locator(&repository, &view, "native", Some(&value)).unwrap(),
            value
        );
        let wrong_repository =
            locator::Locator::new(&repository, "f".repeat(40), "native".into()).unwrap();
        let wrong_checkout =
            locator::Locator::new(&repository, view.repository_id.clone(), "another".into())
                .unwrap();
        for candidate in [&wrong_repository, &wrong_checkout] {
            assert!(
                registration_matches(&view, candidate, &root)
                    .unwrap_err()
                    .to_string()
                    .contains("committed; locator unpublished")
            );
            assert!(
                admitted_locator(&repository, &view, "native", Some(candidate))
                    .unwrap_err()
                    .to_string()
                    .contains("differs from admitted native binding")
            );
        }
        assert!(registration_matches(&view, &value, &other).is_err());
        assert!(
            admitted_locator(&repository, &view, "wrong-explicit", None)
                .unwrap_err()
                .to_string()
                .contains("explicit checkout differs")
        );
        assert!(admitted_locator(Path::new("relative"), &view, "native", None).is_err());
        assert_eq!(owner.checkout_view("native", bounds).await.unwrap(), view);
    }
    /// Real traversal errors remain discovery errors rather than absent-marker fallback.
    #[test]
    /// # Panics
    /// Panics if fixture setup fails or an asserted identity, failure phase, cause or preserved-state result differs.
    fn marker_discovery_does_not_treat_permission_denial_as_absence() {
        use std::os::unix::fs::PermissionsExt;
        // SAFETY: geteuid observes this process without pointer arguments.
        assert_ne!(
            unsafe { libc::geteuid() },
            0,
            "permission fixture requires unprivileged owner"
        );
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        std::fs::create_dir(&root).unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o000)).unwrap();
        let denied_marker = marker(&root);
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(denied_marker.is_err());
        let directory = root.join(".gossil");
        std::fs::create_dir(&directory).unwrap();
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o600)).unwrap();
        let denied_locator = marker(&root);
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(denied_locator.is_err());
        let incomplete = marker(&root).unwrap().unwrap();
        assert_eq!(incomplete.0, root);
        assert!(incomplete.1.is_none());
    }
}
