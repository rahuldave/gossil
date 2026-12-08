//! Adapt explicit scope selection and the recording of all tracked files for the CLI.
//!
//! A commit records a private check-in with `--scope private`, which is the default,
//! or a public check-in with `--scope shared`, on `trunk` or on the shared branch of the
//! checkout. A shared commit on `trunk` in a repository with a private line also
//! records the private check-in that includes it. `--branch NAME` starts a branch of
//! the scope of the commit, and `--close` closes the new check-in.
//! `-n`/`--dry-run` runs the commit and rolls it
//! back. A positional FILE and each flag of `fossil commit` that this build lacks
//! exit 69 and name what is refused, also when the flag has the form `--name=value`.
//!
//! The date is the time of the clock in UTC without `--date-override`, or with `now`,
//! or one millisecond after the newest check-in or control artifact when the clock does
//! not pass it. The write transaction chooses that date, through
//! [`crate::storage::ClockDate`]. A date more than one day after the clock needs
//! `--allow-future`. A commit with nothing of
//! its scope to record exits 1, as `fossil commit` does, and counts the edits that
//! only a commit of the other scope records.
//!
//! ## Recommendations
//! Open the exact checkout, add files and select their scopes explicitly. Next,
//! record all tracked paths of the scope with a comment. Without `--user`, the commit
//! takes the default user of [`crate::vcs_user`] and prints it on its last line.
//! Run a shared commit with `--dry-run` first, because it cannot be taken back.
use crate::storage::{PathScope, PrivateRecordingOutcome, PrivateRecordingRequest, TrackingLimits};
use crate::vcs_open::tracking_limits as limits;
use std::{
    ffi::{OsStr, OsString},
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};
/// The largest comment of one commit, in bytes: 999,994,880.
///
/// Commit stores the comment and the actor in one row of `event`, and SQLite holds a
/// row of at most 1,000,000,000 bytes. The row keeps 1,024 bytes for its other values
/// and 4,096 bytes for the largest actor, so the comment has the rest. Fossil stores
/// the same row, so its `commit` fails at the same size. Git sets no ceiling.
pub(crate) const COMMENT_BYTES: usize =
    crate::storage::EVENT_ROW_BYTES - crate::vcs_open::ACTOR_BYTES;
/// Preserve underlying grammar, admission, storage and output failures.
type Error = Box<dyn std::error::Error>;
/// The flags of `fossil commit` that this build refuses with status 69.
const COMMIT_REFUSED: &[&str] = &[
    "--integrate",
    "--bgcolor",
    "--branchcolor",
    "--allow-fork",
    "--allow-older",
    "--allow-empty",
    "--allow-conflict",
    "--baseline",
    "--delta",
    "--if-changes",
    "--user-override",
    "--editor",
    "--no-prompt",
    "--no-warnings",
    "--no-verify",
    "--no-verify-comment",
    "--nosign",
    "--override-lock",
    "--ignore-clock-skew",
    "--ignore-oversize",
    "--proxy",
    "--trace",
    "-v",
    "--verbose",
    "-w",
    "--wiki",
    "--wm",
    "--wiki-mimetype",
];

/// Refuse a flag of `fossil commit` that this build lacks, with status 69.
/// # Arguments
/// * `flag` - The flag, or `FILE` for a positional argument.
/// # Returns
/// The refusal.
fn unsupported(flag: &str) -> Error {
    let hint = match flag {
        "--private" => {
            ". Gossil's private line takes --scope private, and --branch NAME starts a private branch; Fossil's --private starts a branch named private"
        }
        "--allow-fork" => {
            ". Each line of work needs a name: commit with --branch NAME to start a private branch here"
        }
        _ => "",
    };
    Box::new(crate::storage::Unsupported(format!(
        "gossil: commit does not support {flag} in this build{hint}"
    )))
}
/// Hold the selections of the command line, with the repository and the checkout from
/// the locator of the current folder when the flags are absent.
#[derive(Clone)]
struct Options {
    /// The repository, from `--repository` or the locator of the checkout.
    repository: PathBuf,
    /// The checkout, from `--checkout` or the locator of the checkout.
    checkout: String,
    /// Required explicit scope.
    scope: PathScope,
    /// Explicit repeated scope-selection paths: tracked files, directories that hold
    /// tracked files, or `.` for the root.
    paths: Vec<String>,
    /// The actor of `--user`. A commit without it takes the default user.
    actor: Option<String>,
    /// Explicit comment for recording, from `--comment` or `--message-file`, absent for
    /// scope selection. It is shared, so a retry after a held lock does not copy it.
    /// It is an `Arc<String>` and not an `Arc<str>`, so the bytes that the message
    /// file gave are kept and never copied.
    comment: Option<Arc<String>>,
    /// The date override of a commit, as given: absent, or `now`, for the clock.
    date: Option<String>,
    /// `--allow-future`: let a date more than one day after the clock pass. With no
    /// date, let the command take the millisecond after a newest date that is more
    /// than one day after the clock.
    allow_future: bool,
    /// `--hash`: read and hash every tracked file, as Fossil's `commit --hash` does.
    hash: bool,
    /// `-n`/`--dry-run`: run the commit and roll it back.
    dry_run: bool,
    /// `--branch NAME`: start a new branch, private for a private commit and shared
    /// for a shared one.
    branch: Option<String>,
    /// `--close`: close the branch of the new check-in.
    close: bool,
    /// Each `--tag NAME`, in the order given, which names a tag that the new check-in
    /// carries.
    tags: Vec<String>,
}
/// Parse exact explicit command grammar before any repository observation.
/// # Arguments
/// * `args` - Suffix after the scope or commit verb.
/// * `commit` - Whether private all-tracked recording grammar is required.
/// * `limits` - The path ceilings.
/// * `comment_bytes` - The largest comment, in bytes, [`COMMENT_BYTES`] in the CLI.
/// * `stdin` - Where `--message-file -` reads the comment.
/// # Returns
/// Bounded explicit selectors and recording metadata.
/// # Errors
/// Refuses duplicate/unknown options, missing values, implicit scope, missing
/// all-tracked consent, non-UTF-8 metadata, both `--comment` and `--message-file`,
/// an unreadable message file and exhausted bounds. Refuses a positional FILE, and a
/// flag of `fossil commit` that this build lacks, also in the form `--name=value`, as
/// [`crate::storage::Unsupported`].
fn options(
    args: &[OsString],
    commit: bool,
    limits: TrackingLimits,
    comment_bytes: usize,
    stdin: &mut dyn Read,
) -> Result<Options, Error> {
    if args.len() > 16 + 2 * limits.paths {
        return Err("recording argument count limit".into());
    }
    let (mut repository, mut checkout, mut scope) = (None, None, None);
    let (mut actor, mut comment, mut date) = (None, None, None);
    let mut branch: Option<String> = None;
    let mut comment_flag: Option<&OsStr> = None;
    let mut all = false;
    let (mut hash, mut dry_run, mut nosync) = (false, false, false);
    let mut allow_future = false;
    let mut close = false;
    let mut tags: Vec<String> = Vec::new();
    let mut paths = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if commit {
            // Fossil also takes a flag as `--name=value`, so refuse that form by its name.
            // The name comes from the raw bytes, so a value that is not UTF-8 is refused
            // by the name of its flag too.
            let bytes = arg.as_encoded_bytes();
            let flag = bytes.starts_with(b"-");
            let name = match bytes.iter().position(|byte| *byte == b'=') {
                Some(end) if flag => &bytes[..end],
                _ => bytes,
            };
            if let Ok(name) = std::str::from_utf8(name)
                && (COMMIT_REFUSED.contains(&name) || name == "--private")
            {
                return Err(unsupported(name));
            }
            if !flag {
                // Each commit records every tracked path of its scope.
                return Err(unsupported("FILE"));
            }
        }
        // Fossil also takes --branch=NAME.
        if commit
            && branch.is_none()
            && let Some(name) = arg.to_str().and_then(|text| text.strip_prefix("--branch="))
        {
            branch = Some(name.to_owned());
            continue;
        }
        // Fossil also takes --tag=NAME, and the flag may come again.
        if commit && let Some(name) = arg.to_str().and_then(|text| text.strip_prefix("--tag=")) {
            if tags.len() >= 255 {
                return Err(TOO_MANY_TAGS.into());
            }
            tags.push(name.to_owned());
            continue;
        }
        if arg == "--all-tracked" && commit && !all {
            all = true;
            continue;
        }
        if arg == "--close" && commit && !close {
            close = true;
            continue;
        }
        if arg == "--hash" && commit && !hash {
            hash = true;
            continue;
        }
        if arg == "--allow-future" && commit && !allow_future {
            allow_future = true;
            continue;
        }
        if (arg == "-n" || arg == "--dry-run") && commit && !dry_run {
            dry_run = true;
            continue;
        }
        // Gossil has no autosync, so --nosync changes nothing.
        if arg == "--nosync" && commit && !nosync {
            nosync = true;
            continue;
        }
        // -m and -M are Fossil's short names of --comment and --message-file.
        let arg: &OsStr = match arg.to_str() {
            Some("-m") if commit => OsStr::new("--comment"),
            Some("-M") if commit => OsStr::new("--message-file"),
            Some("-b") if commit => OsStr::new("--branch"),
            _ => arg,
        };
        if !matches!(
            arg.to_str(),
            Some(
                "--repository"
                    | "--checkout"
                    | "--scope"
                    | "--path"
                    | "--user"
                    | "--comment"
                    | "--message-file"
                    | "--date-override"
                    | "--branch"
                    | "--tag"
            )
        ) {
            return Err(unknown_option(arg, commit).into());
        }
        let value = args
            .next()
            .ok_or_else(|| format!("{} requires a value", arg.to_string_lossy()))?;
        if arg == "--repository" && repository.is_none() {
            repository = Some(PathBuf::from(value));
            continue;
        }
        // Git refuses -m beside -F. Fossil takes -m and ignores -M, so refuse both.
        if commit && comment.is_some() && (arg == "--comment" || arg == "--message-file") {
            return Err(if comment_flag == Some(arg) {
                unknown_option(arg, commit)
            } else {
                "commit takes --comment or --message-file, not both".to_owned()
            }
            .into());
        }
        if arg == "--message-file" && commit {
            comment = Some(message_file(value, comment_bytes, stdin)?);
            comment_flag = Some(arg);
            continue;
        }
        let text = value.to_str().ok_or("recording option must be UTF-8")?;
        if text.contains('\0') {
            return Err("recording option contains NUL".into());
        }
        if arg == "--checkout" && checkout.is_none() {
            if text.is_empty() || text.len() > 1024 {
                return Err("checkout identity limit or spelling".into());
            }
            checkout = Some(text.to_owned());
        } else if arg == "--scope" && scope.is_none() {
            scope = Some(match text {
                "private" => PathScope::Private,
                "shared" => PathScope::Shared,
                _ => return Err("explicit supported scope required".into()),
            });
        } else if arg == "--path" && !commit {
            if text.is_empty() || text.len() > limits.path_bytes {
                return Err("scope path limit".into());
            }
            if paths.len() >= limits.paths {
                return Err(crate::vcs_tracking::too_many_paths("scope", limits.paths).into());
            }
            paths.push(text.to_owned());
        } else if arg == "--user" && commit && actor.is_none() {
            if text.is_empty() || text.len() > crate::vcs_open::ACTOR_BYTES {
                return Err("recording actor limit".into());
            }
            actor = Some(text.to_owned());
        } else if arg == "--comment" && commit {
            if text.is_empty() {
                return Err(
                    "the comment is empty, and a commit needs a comment: give -m TEXT, or -M FILE"
                        .into(),
                );
            }
            if text.len() > comment_bytes {
                return Err(format!(
                    "the comment has more than the {comment_bytes} bytes that one comment may have; give a shorter comment, or put it in a file and give -M FILE"
                )
                .into());
            }
            comment = Some(Arc::new(text.to_owned()));
            comment_flag = Some(arg);
        } else if arg == "--branch" && commit && branch.is_none() {
            // The storage checks the rules of a new name.
            branch = Some(text.to_owned());
        } else if arg == "--tag" && commit {
            // The storage checks the rules of a new name, and refuses a name twice.
            if tags.len() >= 255 {
                return Err(TOO_MANY_TAGS.into());
            }
            tags.push(text.to_owned());
        } else if arg == "--date-override" && commit && date.is_none() {
            if text.is_empty() || text.len() > 64 {
                return Err("recording date limit".into());
            }
            // Refuse a date in a form that Gossil does not read before the repository
            // opens. The clock is read again for the commit itself.
            crate::date_option::resolve(Some(text), true, crate::date_option::clock())?;
            date = Some(text.to_owned());
        } else {
            return Err(unknown_option(arg, commit).into());
        }
    }
    // A commit records every tracked path of its scope, as `fossil commit` with no FILE
    // does, so --all-tracked is the default and stays accepted.
    if commit && comment.is_none() {
        return Err(MISSING_METADATA.into());
    }
    if !commit && paths.is_empty() {
        return Err("scope requires at least one --path PATH".into());
    }
    let (repository, checkout) = crate::vcs_open::infer_selection(repository, checkout)?;
    // Each path is relative to the current folder, as in Fossil and Git.
    let paths = crate::vcs_open::tree_paths(paths)?;
    Ok(Options {
        repository,
        checkout,
        // A commit without --scope records the private scope. Scope selection names it.
        scope: match (scope, commit) {
            (Some(scope), _) => scope,
            (None, true) => PathScope::Private,
            (None, false) => return Err("scope requires --scope shared|private".into()),
        },
        paths,
        actor,
        comment,
        date,
        allow_future,
        hash,
        dry_run,
        branch,
        close,
        tags,
    })
}
/// Refuse an option that the command does not take here, or that it gives twice.
/// # Arguments
/// * `arg` - The option.
/// * `commit` - Whether the command is commit, and not scope.
/// # Returns
/// The refusal, which names the option and ends with the usage line.
fn unknown_option(arg: &OsStr, commit: bool) -> String {
    let (name, usage) = if commit {
        ("commit", COMMIT_USAGE)
    } else {
        ("scope", SCOPE_USAGE)
    };
    format!(
        "{name} does not know the option {}, or it is given twice\n{usage}",
        arg.to_string_lossy()
    )
}

/// The usage line of commit.
const COMMIT_USAGE: &str = "Usage: gos v commit [--repository REPO] [--checkout ID] [--scope private|shared] [--all-tracked] [--user ACTOR] -m|--comment TEXT|-M|--message-file FILE [--date-override DATE] [--allow-future] [-b|--branch NAME] [--tag NAME ...] [--close] [--hash] [-n|--dry-run] [--nosync]";

/// The usage line of scope.
const SCOPE_USAGE: &str = "Usage: gos v scope [--repository REPO] [--checkout ID] --scope private|shared --path PATH [--path PATH ...]";

/// The refusal of more `--tag` options than one commit takes.
const TOO_MANY_TAGS: &str = "commit takes at most 255 --tag options";

/// The refusal of a commit that lacks one of its required options.
const MISSING_METADATA: &str =
    "commit requires a comment: give -m|--comment TEXT or -M|--message-file FILE";

/// Read the comment of a commit from a file, as `fossil commit -M FILE` and
/// `git commit -F FILE` do.
///
/// The name `-` reads standard input, as in Fossil and Git. A UTF-8 byte order mark at
/// the start is dropped, as Fossil drops it. The rest is kept as written, the last
/// newline included, as Fossil keeps it.
/// # Arguments
/// * `path` - The file, relative to the current directory, or `-`.
/// * `ceiling` - The largest comment, in bytes.
/// * `stdin` - Where `-` reads.
/// # Returns
/// The comment.
/// # Errors
/// Refuses a file that cannot be read, a file of more than `ceiling` bytes, and a
/// comment that is empty, holds a NUL or is not UTF-8.
fn message_file(path: &OsStr, ceiling: usize, stdin: &mut dyn Read) -> Result<Arc<String>, Error> {
    let shown = Path::new(path).display();
    let unreadable = |e: std::io::Error| format!("cannot read the message file {shown}: {e}");
    let too_large = || {
        format!(
            "the message file {shown} has more than the {ceiling} bytes that one comment may have"
        )
    };
    // One byte past the ceiling shows a file that is too large, without reading more.
    let limit = u64::try_from(ceiling).unwrap_or(u64::MAX).saturating_add(1);
    let mut bytes = Vec::new();
    if path == "-" {
        stdin
            .take(limit)
            .read_to_end(&mut bytes)
            .map_err(unreadable)?;
    } else {
        let file = std::fs::File::open(path).map_err(unreadable)?;
        let metadata = file.metadata().map_err(unreadable)?;
        if metadata.is_file() {
            if metadata.len() > limit - 1 {
                return Err(too_large().into());
            }
            // The size is known, so reserve it once and not by doubling.
            bytes.reserve_exact(usize::try_from(metadata.len()).unwrap_or(ceiling));
        }
        file.take(limit)
            .read_to_end(&mut bytes)
            .map_err(unreadable)?;
    }
    if bytes.len() > ceiling {
        return Err(too_large().into());
    }
    // Drop the UTF-8 byte order mark in place, so that the comment keeps the one buffer
    // that it was read into, and a comment at the ceiling is never held twice.
    if bytes.starts_with(b"\xEF\xBB\xBF") {
        bytes.drain(..3);
    }
    if bytes.is_empty() {
        return Err(
            format!("the message file {shown} is empty, and a commit needs a comment").into(),
        );
    }
    if bytes.contains(&0) {
        return Err(format!("the message file {shown} contains NUL").into());
    }
    let text =
        String::from_utf8(bytes).map_err(|_| format!("the message file {shown} is not UTF-8"))?;
    Ok(Arc::new(text))
}
/// Write what a dry run of a commit would record.
///
/// A shared commit cannot be taken back. So its dry run names each path whose bytes it
/// would publish, a file that moves to the shared scope included, with one
/// `PUBLISH path` line each. It also names each file that moves to the private scope,
/// with one `WITHDRAW path` line each. Then it gives the comment that it would publish as a JSON string, on a
/// line that starts `Public comment: `.
/// # Arguments
/// * `scope` - The scope of the commit, the name of the new branch of `--branch`, and
///   each tag of `--tag`. A shared commit names the branch first, in a
///   `PUBLISH branch NAME` line, and then each tag, sorted, in a `PUBLISH tag NAME`
///   line each.
/// * `kind` - The name of the scope.
/// * `name` - The hash of the check-in that the commit would record.
/// * `paired` - The hash of the private check-in that a shared commit would record
///   beside it.
/// * `changed` - The paths that the check-in would store, and each file that leaves
///   the shared line.
/// * `comment` - The comment.
/// # Returns
/// The report, without its last newline.
/// # Errors
/// Refuses a comment that JSON cannot encode, which does not occur for UTF-8 text.
fn dry_run_report(
    scope: (PathScope, Option<&str>, &[String]),
    kind: &str,
    name: &str,
    paired: Option<&str>,
    changed: (&[String], &[String]),
    comment: &str,
) -> Result<String, Error> {
    let (changed, withdrawn) = changed;
    let (scope, branch, tags) = scope;
    let mut report = String::new();
    if scope == PathScope::Shared {
        if let Some(branch) = branch {
            report.push_str(&format!("PUBLISH branch {branch}\n"));
        }
        let mut tags: Vec<&String> = tags.iter().collect();
        tags.sort_unstable();
        for tag in tags {
            report.push_str(&format!("PUBLISH tag {tag}\n"));
        }
        for path in changed {
            report.push_str(&format!("PUBLISH {path}\n"));
        }
        for path in withdrawn {
            report.push_str(&format!("WITHDRAW {path}\n"));
        }
        report.push_str(&format!(
            "Public comment: {}\n",
            serde_json::to_string(comment)?
        ));
    }
    report.push_str(&format!(
        "Dry run, nothing recorded: the commit would record the {kind} check-in {name}"
    ));
    if let Some(paired) = paired {
        report.push_str(&format!(" and the private check-in {paired}"));
    }
    Ok(report)
}

/// Give the refusal of a commit that has nothing to record.
///
/// A commit records the files of its scope. So an edit of a file of the other scope, and
/// a change of scope, stay pending. The refusal counts them and names the commit that
/// records them.
/// # Arguments
/// * `owner` - The open repository.
/// * `view` - The admitted checkout.
/// * `scope` - The scope of the commit.
/// # Returns
/// The refusal, which starts `No changes` when nothing is pending, and otherwise
/// `No private changes` or `No shared changes`.
/// # Errors
/// Gives the failure of the check of the edits, which writes nothing.
async fn no_change(
    owner: &mut crate::storage::LocalOwnerRepository,
    view: &crate::storage::CheckoutView,
    scope: PathScope,
) -> Result<String, Error> {
    let changes = owner
        .checkout_changes(
            &view.checkout_id,
            false,
            crate::vcs_open::limits(),
            limits(),
        )
        .await?;
    let scopes = owner
        .path_scopes(&view.checkout_id, crate::vcs_open::limits(), limits())
        .await?;
    let moves = owner
        .scope_moves(&view.checkout_id, crate::vcs_open::limits(), limits())
        .await?;
    Ok(no_change_message(scope, &changes, &scopes, &moves))
}

/// Word the refusal of a commit that has nothing to record.
/// # Arguments
/// * `scope` - The scope of the commit.
/// * `changes` - The state of each tracked path.
/// * `scopes` - The chosen scope of each tracked path.
/// * `moves` - Each recorded file whose chosen scope differs from its recorded scope.
/// # Returns
/// The refusal.
fn no_change_message(
    scope: PathScope,
    changes: &[crate::storage::TrackedChange],
    scopes: &[crate::storage::PathScopeSelection],
    moves: &[crate::storage::ScopeMove],
) -> String {
    let chosen: std::collections::BTreeMap<&str, PathScope> = scopes
        .iter()
        .map(|entry| (entry.path.as_str(), entry.scope))
        .collect();
    let moved: std::collections::BTreeSet<&str> =
        moves.iter().map(|change| change.path.as_str()).collect();
    let (this, that, other) = match scope {
        PathScope::Private => ("private", "shared", PathScope::Shared),
        PathScope::Shared => ("shared", "private", PathScope::Private),
    };
    let edited = changes
        .iter()
        .filter(|change| {
            change.state != crate::storage::TrackedState::Unchanged
                && !moved.contains(change.path.as_str())
                && chosen.get(change.path.as_str()) == Some(&other)
        })
        .count();
    if edited == 0 && moves.is_empty() {
        return "No changes: no tracked file of the commit has changed, so it records nothing"
            .to_owned();
    }
    let mut message = format!("No {this} changes");
    if edited > 0 {
        let (noun, it) = if edited == 1 {
            ("file is", "it")
        } else {
            ("files are", "them")
        };
        let record = match scope {
            PathScope::Private => format!("gos v commit --scope shared, which publishes {it}"),
            PathScope::Shared => "gos v commit, without --scope".to_owned(),
        };
        message.push_str(&format!(
            ": {edited} {that} {noun} edited, which only a {that} commit records; record {it} with {record}"
        ));
    }
    if !moves.is_empty() {
        let count = moves.len();
        let noun = if count == 1 {
            "file changes"
        } else {
            "files change"
        };
        let lead = if edited > 0 { ";" } else { ":" };
        message.push_str(&format!(
            "{lead} {count} {noun} scope, which only the next shared commit records"
        ));
    }
    message
}

/// Give the line of a shared commit for each file that it withdrew from the shared line.
/// # Arguments
/// * `withdrawn` - Each file that moved to the private scope.
/// # Returns
/// One line for each file, each after a newline, or nothing.
fn withdrawal_lines(withdrawn: &[String]) -> String {
    withdrawn
        .iter()
        .map(|path| {
            format!(
                "\nNow private: {path}. Each earlier shared check-in, and each clone of it, still holds its shared versions"
            )
        })
        .collect()
}

/// Admit the existing locator binding and execute one explicit scope or commit operation.
/// # Arguments
/// * `args` - Exact suffix following the selected verb.
/// * `commit` - Select private recording rather than explicit scope persistence.
/// # Returns
/// Success after the committed result has been written to standard output.
/// # Errors
/// Propagates grammar, message file, locator, authority, capture, SQL, transaction
/// and output errors. A bad `--message-file`, from a file or standard input, is
/// refused before the repository opens. A dry run of a commit does not finish an
/// interrupted update, and it refuses the checkout. Output failure after COMMIT cannot
/// undo a durable operation.
/// # Panics
/// Panics if called from an already running Tokio runtime.
pub(crate) fn run(args: &[OsString], commit: bool) -> Result<(), Error> {
    let options = options(
        args,
        commit,
        limits(),
        COMMENT_BYTES,
        &mut std::io::stdin().lock(),
    )?;
    // Without --date-override, or with `now`, the commit takes its date in its write
    // transaction, after the newest check-in, so another commit never takes it first.
    let clock = options
        .date
        .as_deref()
        .is_none_or(|date| date == "now")
        .then_some(crate::storage::ClockDate {
            allow_future: options.allow_future,
        });
    let attempt = || {
        let options = options.clone();
        async move {
            let date = crate::date_option::resolve(
                options.date.as_deref(),
                options.allow_future,
                crate::date_option::clock(),
            )?;
            // A dry run writes nothing, so it finishes no interrupted update. It notes
            // the update, as a read does, and the commit then refuses the checkout.
            let (mut owner, view) = if commit && options.dry_run {
                crate::vcs_open::admit_existing_dry(options.repository, options.checkout).await?
            } else {
                crate::vcs_open::admit_existing(options.repository, options.checkout).await?
            };
            if commit {
                // Without --user, the commit takes the default user, and says so.
                let (actor, source) =
                    crate::vcs_user::choose(&mut owner, &view, options.actor.as_deref()).await?;
                let user_note = crate::vcs_user::note(&actor, source.as_ref());
                let tracked = owner
                    .tracked_paths(&view.checkout_id, crate::vcs_open::limits(), limits())
                    .await?;
                // A path that `rm` marked is left out of the check-in.
                let removed: std::collections::BTreeSet<String> = owner
                    .removed_paths(&view.checkout_id, crate::vcs_open::limits(), limits())
                    .await?
                    .into_iter()
                    .collect();
                let paths: Vec<&str> = tracked
                    .iter()
                    .filter(|path| !removed.contains(*path))
                    .map(String::as_str)
                    .collect();
                let request = PrivateRecordingRequest {
                    clock,
                    hash_every_file: options.hash,
                    expected: &view,
                    paths: &paths,
                    scope: options.scope,
                    actor: actor.as_bytes(),
                    comment: options
                        .comment
                        .as_deref()
                        .ok_or("missing recording comment")?
                        .as_bytes(),
                    date: date.as_bytes(),
                };
                let tags: Vec<&str> = options.tags.iter().map(String::as_str).collect();
                let outcome = if options.branch.is_some() || options.close || !tags.is_empty() {
                    let commit = crate::storage::CommitOptions {
                        branch: options.branch.as_deref(),
                        close: options.close,
                        tags: &tags,
                        dry_run: options.dry_run,
                    };
                    owner
                        .commit_with_options(
                            &view.checkout_id,
                            request,
                            commit,
                            crate::vcs_open::limits(),
                            limits(),
                        )
                        .await?
                } else if options.dry_run {
                    owner
                        .dry_run_tracked_files(
                            &view.checkout_id,
                            request,
                            crate::vcs_open::limits(),
                            limits(),
                        )
                        .await?
                } else {
                    owner
                        .commit_private_tracked_files(
                            &view.checkout_id,
                            request,
                            crate::vcs_open::limits(),
                            limits(),
                        )
                        .await?
                };
                let (mut message, warnings) = match outcome {
                    PrivateRecordingOutcome::Recorded {
                        native_name,
                        paired,
                        changed,
                        withdrawn,
                        ..
                    } => {
                        let kind = match options.scope {
                            PathScope::Shared => "shared",
                            PathScope::Private => "private",
                        };
                        if options.dry_run {
                            let comment = options.comment.as_deref().map_or("", String::as_str);
                            (
                                dry_run_report(
                                    (options.scope, options.branch.as_deref(), &options.tags),
                                    kind,
                                    &native_name,
                                    paired.as_deref(),
                                    (&changed, &withdrawn),
                                    comment,
                                )?,
                                Vec::new(),
                            )
                        } else {
                            // Warn only for the files that this check-in stored, as Fossil does.
                            let changed: Vec<&str> = changed.iter().map(String::as_str).collect();
                            let mut message = format!("Recorded {kind} check-in: {native_name}");
                            if let Some(paired) = &paired {
                                message.push_str(&format!("\nRecorded private check-in: {paired}"));
                            }
                            message.push_str(&withdrawal_lines(&withdrawn));
                            (
                                message,
                                crate::vcs_open::large_file_warnings(
                                    &view.registered_root,
                                    &changed,
                                ),
                            )
                        }
                    }
                    // As `fossil commit` with no change, a commit that records nothing
                    // exits 1, and names what only a commit of the other scope records.
                    PrivateRecordingOutcome::NoChange { .. } => {
                        return Err(no_change(&mut owner, &view, options.scope).await?.into());
                    }
                };
                if !user_note.is_empty() {
                    message.push('\n');
                    message.push_str(&user_note);
                }
                Ok::<_, Error>((message, warnings))
            } else {
                // A path that is not a tracked file selects every tracked path below it.
                let paths: Vec<&str> = options.paths.iter().map(String::as_str).collect();
                let outcome = owner
                    .select_scopes(
                        &view.checkout_id,
                        &view,
                        &paths,
                        options.scope,
                        crate::vcs_open::limits(),
                        limits(),
                    )
                    .await?;
                Ok((format!("Selected scopes: {}", outcome.selected), Vec::new()))
            }
        }
    };
    let (message, warnings) = tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(crate::vcs_open::retry_locked(attempt, |error: &Error| {
            crate::vcs_open::is_locked(&**error)
        }))?;
    for warning in warnings {
        eprintln!("{warning}");
    }
    use std::io::Write;
    writeln!(std::io::stdout().lock(), "{message}")?;
    Ok(())
}
#[cfg(test)]
/// Check explicit scope and all-tracked recording command grammar.
mod tests {
    use super::*;

    /// A commit with nothing to record names what only the other scope records.
    #[test]
    fn no_change_names_the_edits_of_the_other_scope() {
        use crate::storage::{PathScopeSelection, ScopeMove, TrackedChange, TrackedState};
        let change = |path: &str, state| TrackedChange {
            path: path.into(),
            state,
        };
        let chosen = |path: &str, scope| PathScopeSelection {
            path: path.into(),
            scope,
        };
        let scopes = [
            chosen("a", PathScope::Shared),
            chosen("b", PathScope::Shared),
            chosen("p", PathScope::Private),
            chosen("m", PathScope::Shared),
        ];
        let unchanged = [
            change("a", TrackedState::Unchanged),
            change("p", TrackedState::Unchanged),
        ];
        assert!(
            no_change_message(PathScope::Private, &unchanged, &scopes, &[])
                .starts_with("No changes: ")
        );
        let one = [
            change("a", TrackedState::Edited),
            change("p", TrackedState::Unchanged),
        ];
        assert_eq!(
            no_change_message(PathScope::Private, &one, &scopes, &[]),
            "No private changes: 1 shared file is edited, which only a shared commit records; record it with gos v commit --scope shared, which publishes it"
        );
        let two = [
            change("a", TrackedState::Edited),
            change("b", TrackedState::Removed),
        ];
        assert!(
            no_change_message(PathScope::Private, &two, &scopes, &[]).contains(
                "2 shared files are edited, which only a shared commit records; record them with"
            )
        );
        let private = [change("p", TrackedState::Edited)];
        assert_eq!(
            no_change_message(PathScope::Shared, &private, &scopes, &[]),
            "No shared changes: 1 private file is edited, which only a private commit records; record it with gos v commit, without --scope"
        );
        // A change of scope is counted apart, and not as an edit.
        let moves = [ScopeMove {
            path: "m".into(),
            recorded: PathScope::Private,
            chosen: PathScope::Shared,
        }];
        let moved = [change("m", TrackedState::Edited)];
        assert_eq!(
            no_change_message(PathScope::Private, &moved, &scopes, &moves),
            "No private changes: 1 file changes scope, which only the next shared commit records"
        );
        let two = [
            ScopeMove {
                path: "m".into(),
                recorded: PathScope::Private,
                chosen: PathScope::Shared,
            },
            ScopeMove {
                path: "n".into(),
                recorded: PathScope::Shared,
                chosen: PathScope::Private,
            },
        ];
        let message = no_change_message(PathScope::Private, &[], &scopes, &two);
        assert!(message.contains("2 files change scope"), "{message}");
    }

    /// Parse with the ceilings of the CLI.
    /// # Arguments
    /// * `args` - Suffix after the scope or commit verb.
    /// * `commit` - Whether private all-tracked recording grammar is required.
    /// # Returns
    /// The result of the parser.
    fn options(args: &[OsString], commit: bool) -> Result<Options, Error> {
        super::options(args, commit, limits(), COMMENT_BYTES, &mut std::io::empty())
    }

    /// `--tag` takes at most 255 tags, in each form of the flag, and gives them in order.
    #[test]
    fn commit_takes_at_most_255_tags() {
        let base = [
            "--repository",
            "r",
            "--checkout",
            "w",
            "--all-tracked",
            "--user",
            "a",
            "--comment",
            "m",
            "--date-override",
            "2026-11-20T00:00:01",
        ];
        for form in ["--tag", "--tag="] {
            let mut values: Vec<OsString> = base.iter().map(OsString::from).collect();
            for index in 0..256 {
                if form == "--tag" {
                    values.push("--tag".into());
                    values.push(format!("t{index}").into());
                } else {
                    values.push(format!("--tag=t{index}").into());
                }
                let parsed = options(&values, true);
                if index < 255 {
                    assert_eq!(parsed.unwrap().tags.len(), index + 1, "{form}");
                } else {
                    assert_eq!(parsed.err().unwrap().to_string(), TOO_MANY_TAGS, "{form}");
                }
            }
        }
    }

    /// Keep each metadata ceiling inclusive and reject empty, oversized or NUL input.
    #[test]
    /// # Panics
    /// Panics if the parser accepts refused input or rejects the admitted grammar and bounds.
    fn metadata_byte_boundaries_precede_repository_access() {
        let base: Vec<OsString> = [
            "--repository",
            "absent-repository",
            "--checkout",
            "work",
            "--scope",
            "private",
            "--all-tracked",
            "--user",
            "Actor",
            "--comment",
            "Message",
            "--date-override",
            "2026-11-20T00:00:01",
        ]
        .into_iter()
        .map(OsString::from)
        .collect();
        // A comment ceiling of 5,000 bytes stands for COMMENT_BYTES, which no argument reaches.
        let options = |args: &[OsString], commit| {
            super::options(args, commit, limits(), 5000, &mut std::io::empty())
        };
        for (index, ceiling, error) in [
            (3, 1024, "checkout identity limit or spelling"),
            (8, 4096, "recording actor limit"),
            (10, 5000, "the comment"),
            (12, 64, "recording date limit"),
        ] {
            let mut args = base.clone();
            // Text of 64 bytes is not a date that Gossil reads, so the date checks only
            // the refusals of the ceiling.
            args[index] = "x".repeat(ceiling).into();
            assert!(
                index == 12 || options(&args, true).is_ok(),
                "inclusive ceiling {index}"
            );
            for size in [0, ceiling + 1] {
                args[index] = "x".repeat(size).into();
                assert!(
                    options(&args, true)
                        .err()
                        .unwrap()
                        .to_string()
                        .starts_with(error),
                    "{index} {size}"
                );
            }
            args[index] = "prefix\0suffix".into();
            assert_eq!(
                options(&args, true).err().unwrap().to_string(),
                "recording option contains NUL"
            );
        }
        // The ceiling counts the bytes of the comment, and not of its C card, which
        // writes each space as two bytes. So a comment of spaces at the ceiling passes.
        let mut args = base.clone();
        args[10] = " ".repeat(5000).into();
        assert_eq!(
            *options(&args, true).unwrap().comment.unwrap(),
            " ".repeat(5000)
        );
    }

    /// The ceiling of a comment in the CLI leaves room in one `event` row for the largest
    /// actor, and its encoded form always fits one manifest.
    #[test]
    /// # Panics
    /// Panics if the ceiling differs from 999,994,880 bytes.
    fn comment_ceiling_fits_one_event_row() {
        assert_eq!(COMMENT_BYTES, 999_994_880);
        assert_eq!(
            COMMENT_BYTES + crate::vcs_open::ACTOR_BYTES + 1024,
            1_000_000_000
        );
        // Each space takes two bytes in the manifest, and the manifest still fits.
        assert!(2 * COMMENT_BYTES < crate::vcs_open::limits().parser.input_bytes);
    }

    /// The flags of a commit with the comment read from `FILE`.
    /// # Arguments
    /// * `file` - The value of `--message-file`.
    /// # Returns
    /// The complete arguments of a commit.
    fn with_message_file(file: &OsStr) -> Vec<OsString> {
        let mut args: Vec<OsString> = [
            "--repository",
            "repo",
            "--checkout",
            "work",
            "--scope",
            "private",
            "--all-tracked",
            "--user",
            "Actor",
            "--date-override",
            "2026-11-20T00:00:01",
            "--message-file",
        ]
        .into_iter()
        .map(OsString::from)
        .collect();
        args.push(file.to_owned());
        args
    }

    /// Parse a commit whose comment comes from `--message-file`, with a ceiling of 100 bytes.
    /// # Arguments
    /// * `file` - The value of `--message-file`.
    /// * `stdin` - What `-` reads.
    /// # Returns
    /// The comment, or the refusal as text.
    fn message(file: &OsStr, stdin: &[u8]) -> Result<String, String> {
        super::options(
            &with_message_file(file),
            true,
            limits(),
            100,
            &mut std::io::Cursor::new(stdin.to_vec()),
        )
        .map(|options| options.comment.unwrap().to_string())
        .map_err(|error| error.to_string())
    }

    /// Read the comment from a file or from standard input, as Fossil's `-M` does.
    #[test]
    /// # Panics
    /// Panics if a comment differs from the bytes of its file, or a bad file is accepted.
    fn message_file_reads_the_comment_as_written() {
        let temp = tempfile::tempdir().unwrap();
        let file = |name: &str, bytes: &[u8]| {
            let path = temp.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            path.into_os_string()
        };
        let text = "Line one [link]\n\nLine three\twith a tab\n";
        assert_eq!(
            message(&file("plain", text.as_bytes()), b""),
            Ok(text.to_owned())
        );
        let marked = [b"\xEF\xBB\xBF".as_slice(), text.as_bytes()].concat();
        assert_eq!(message(&file("marked", &marked), b""), Ok(text.to_owned()));
        assert_eq!(
            message(OsStr::new("-"), text.as_bytes()),
            Ok(text.to_owned())
        );
        assert_eq!(message(OsStr::new("-"), &marked), Ok(text.to_owned()));
        // The ceiling is inclusive, through a file and through standard input.
        let full = "c".repeat(100);
        assert_eq!(
            message(&file("full", full.as_bytes()), b""),
            Ok(full.clone())
        );
        assert_eq!(message(OsStr::new("-"), full.as_bytes()), Ok(full.clone()));
        let over = file("over", "c".repeat(101).as_bytes());
        assert_eq!(
            message(&over, b""),
            Err(format!(
                "the message file {} has more than the 100 bytes that one comment may have",
                Path::new(&over).display()
            ))
        );
        assert_eq!(
            message(OsStr::new("-"), "c".repeat(101).as_bytes()),
            Err("the message file - has more than the 100 bytes that one comment may have".into())
        );
        for (name, bytes, refusal) in [
            (
                "empty",
                b"".as_slice(),
                "is empty, and a commit needs a comment",
            ),
            (
                "mark-only",
                b"\xEF\xBB\xBF",
                "is empty, and a commit needs a comment",
            ),
            ("nul", b"a\0b", "contains NUL"),
            ("latin", b"caf\xE9", "is not UTF-8"),
        ] {
            let path = file(name, bytes);
            assert_eq!(
                message(&path, b""),
                Err(format!(
                    "the message file {} {refusal}",
                    Path::new(&path).display()
                ))
            );
            assert_eq!(
                message(OsStr::new("-"), bytes),
                Err(format!("the message file - {refusal}"))
            );
        }
        let absent = temp.path().join("absent").into_os_string();
        assert!(message(&absent, b"").unwrap_err().starts_with(&format!(
            "cannot read the message file {}: ",
            Path::new(&absent).display()
        )));
        assert!(
            message(temp.path().as_os_str(), b"")
                .unwrap_err()
                .starts_with("cannot read the message file ")
        );
        // The name of the file need not be UTF-8; only the comment must be.
        {
            use std::os::unix::ffi::OsStrExt;
            let odd = temp.path().join(OsStr::from_bytes(b"note-\xff"));
            std::fs::write(&odd, b"odd name").unwrap();
            assert_eq!(message(odd.as_os_str(), b""), Ok("odd name".into()));
        }
        // A comment of spaces at the ceiling passes, though its C card is twice as long.
        let spaces = file("spaces", " ".repeat(100).as_bytes());
        assert_eq!(message(&spaces, b""), Ok(" ".repeat(100)));
    }

    /// The parser takes one comment option, and refuses both options, a repeated option and
    /// a message file outside commit.
    #[test]
    /// # Panics
    /// Panics if the parser accepts two comments or a message file for scope.
    fn message_file_and_comment_exclude_each_other() {
        let parse = |args: &[OsString], commit| {
            super::options(
                args,
                commit,
                limits(),
                100,
                &mut std::io::Cursor::new(b"from stdin".to_vec()),
            )
            .map_err(|error| error.to_string())
        };
        let mut both = with_message_file(OsStr::new("-"));
        both.extend([OsString::from("--comment"), OsString::from("text")]);
        assert_eq!(
            parse(&both, true).err().unwrap(),
            "commit takes --comment or --message-file, not both"
        );
        let mut both: Vec<OsString> = vec!["--comment".into(), "text".into()];
        both.extend(with_message_file(OsStr::new("-")));
        assert_eq!(
            parse(&both, true).err().unwrap(),
            "commit takes --comment or --message-file, not both"
        );
        let mut twice: Vec<OsString> = vec!["--comment".into(), "a".into()];
        twice.extend(with_message_file(OsStr::new("-")));
        twice.truncate(twice.len() - 2);
        twice.extend(["--comment".into(), "b".into()]);
        assert!(
            parse(&twice, true)
                .err()
                .unwrap()
                .contains("does not know the option")
        );
        let mut twice = with_message_file(OsStr::new("-"));
        twice.extend(["--message-file".into(), "-".into()]);
        assert!(
            parse(&twice, true)
                .err()
                .unwrap()
                .contains("does not know the option")
        );
        let mut dangling = with_message_file(OsStr::new("-"));
        dangling.pop();
        assert!(
            parse(&dangling, true)
                .err()
                .unwrap()
                .ends_with("requires a value")
        );
        let scope: Vec<OsString> = [
            "--repository",
            "repo",
            "--checkout",
            "work",
            "--scope",
            "private",
            "--path",
            "a",
            "--message-file",
            "-",
        ]
        .into_iter()
        .map(OsString::from)
        .collect();
        assert!(
            parse(&scope, false)
                .err()
                .unwrap()
                .contains("does not know the option")
        );
        assert_eq!(
            parse(&with_message_file(OsStr::new("-")), true)
                .unwrap()
                .comment
                .as_deref()
                .map(String::as_str),
            Some("from stdin")
        );
    }

    /// Bound raw argument count, per-path bytes and the complete explicit path list.
    #[test]
    /// # Panics
    /// Panics if the parser accepts refused input or rejects the admitted grammar and bounds.
    fn scope_path_and_argument_count_boundaries_are_explicit() {
        let base: Vec<OsString> = [
            "--repository",
            "absent-repository",
            "--checkout",
            "work",
            "--scope",
            "private",
        ]
        .into_iter()
        .map(OsString::from)
        .collect();
        let small = TrackingLimits {
            paths: 3,
            ..limits()
        };
        let too_many = vec![OsString::from("--path"); 17 + 2 * small.paths];
        assert_eq!(
            super::options(
                &too_many,
                false,
                small,
                COMMENT_BYTES,
                &mut std::io::empty()
            )
            .err()
            .unwrap()
            .to_string(),
            "recording argument count limit"
        );
        let mut args = base.clone();
        args.extend([OsString::from("--path"), "p".repeat(4096).into()]);
        assert!(options(&args, false).is_ok());
        for size in [0, 4097] {
            args[7] = "p".repeat(size).into();
            assert_eq!(
                options(&args, false).err().unwrap().to_string(),
                "scope path limit"
            );
        }
        let mut args = base;
        for index in 0..small.paths {
            args.extend([OsString::from("--path"), format!("file-{index}").into()]);
        }
        assert_eq!(
            super::options(&args, false, small, COMMENT_BYTES, &mut std::io::empty())
                .unwrap()
                .paths
                .len(),
            3
        );
        args.extend([OsString::from("--path"), OsString::from("one-more")]);
        assert_eq!(
            super::options(&args, false, small, COMMENT_BYTES, &mut std::io::empty())
                .err()
                .unwrap()
                .to_string(),
            "scope names more than the 3 paths that one command may name"
        );
    }

    /// Reject implicit selection, metadata duplication and unsupported commit grammar.
    #[test]
    /// # Panics
    /// Panics if the parser accepts refused input or rejects the admitted grammar and bounds.
    fn grammar_requires_explicit_scope_and_complete_recording_intent() {
        let args = |values: &[&str]| values.iter().map(OsString::from).collect::<Vec<_>>();
        let base = [
            "--repository",
            "repo",
            "--checkout",
            "work",
            "--scope",
            "private",
        ];
        let mut valid = base.to_vec();
        valid.extend([
            "--all-tracked",
            "--user",
            "Actor",
            "--comment",
            "Message",
            "--date-override",
            "2026-11-20T00:00:01",
        ]);
        assert!(!options(&args(&valid), true).unwrap().hash);
        let mut hashed = valid.clone();
        hashed.push("--hash");
        assert!(options(&args(&hashed), true).unwrap().hash);
        hashed.push("--hash");
        assert!(options(&args(&hashed), true).is_err());
        let mut scope_hash = base.to_vec();
        scope_hash.extend(["--path", "a", "--hash"]);
        assert!(options(&args(&scope_hash), false).is_err());
        // A commit without --scope records the private scope; scope selection names it.
        let mut unscoped = valid.clone();
        let start = unscoped
            .iter()
            .position(|value| *value == "--scope")
            .unwrap();
        drop(unscoped.drain(start..start + 2));
        assert_eq!(
            options(&args(&unscoped), true).unwrap().scope,
            PathScope::Private
        );
        let mut selection = unscoped[..start].to_vec();
        selection.extend(["--path", "a"]);
        assert_eq!(
            options(&args(&selection), false).err().unwrap().to_string(),
            "scope requires --scope shared|private"
        );
        let metadata_required = MISSING_METADATA;
        for (flag, width, diagnostic) in [
            ("--repository", 2, "no checkout holds"),
            ("--checkout", 2, "no checkout holds"),
            ("--comment", 2, metadata_required),
        ] {
            let mut values = valid.clone();
            let start = values.iter().position(|value| *value == flag).unwrap();
            drop(values.drain(start..start + width));
            assert!(
                options(&args(&values), true)
                    .err()
                    .unwrap()
                    .to_string()
                    .starts_with(diagnostic),
                "omitted {flag}"
            );
        }
        // --all-tracked and --user are optional, as in `fossil commit`.
        for (flag, width) in [("--all-tracked", 1), ("--user", 2)] {
            let mut values = valid.clone();
            let start = values.iter().position(|value| *value == flag).unwrap();
            drop(values.drain(start..start + width));
            assert!(options(&args(&values), true).is_ok(), "omitted {flag}");
        }
        let mut dangling = valid.clone();
        dangling.push("--comment");
        assert!(
            options(&args(&dangling), true)
                .err()
                .unwrap()
                .to_string()
                .ends_with("requires a value")
        );
        {
            use std::os::unix::ffi::OsStringExt;
            for flag in [
                "--checkout",
                "--scope",
                "--user",
                "--comment",
                "--date-override",
            ] {
                let mut values = args(&valid);
                let index = valid.iter().position(|value| *value == flag).unwrap() + 1;
                values[index] = OsString::from_vec(vec![0xff]);
                assert_eq!(
                    options(&values, true).err().unwrap().to_string(),
                    "recording option must be UTF-8",
                    "invalid UTF-8 in {flag}"
                );
            }
            let mut values = args(&base);
            values.extend([OsString::from("--path"), OsString::from_vec(vec![0xff])]);
            assert_eq!(
                options(&values, false).err().unwrap().to_string(),
                "recording option must be UTF-8"
            );
        }
        assert!(options(&args(&base), true).is_err());
        for suffix in [
            vec!["--all-tracked"],
            vec!["--scope", "private"],
            vec!["--user", "Other"],
            vec!["--path", "file"],
            vec!["--date-override", "other"],
            vec!["--force"],
        ] {
            let mut values = valid.clone();
            values.extend(suffix);
            assert!(options(&args(&values), true).is_err());
        }
        valid[5] = "shared";
        assert_eq!(
            options(&args(&valid), true).unwrap().scope,
            PathScope::Shared
        );
        valid[5] = "public";
        assert!(options(&args(&valid), true).is_err());
        let mut scope = base.to_vec();
        scope.extend(["--path", "a", "--path", "b"]);
        assert!(options(&args(&scope), false).is_ok());
        assert!(options(&args(&base), false).is_err());
    }

    /// The short names, the dry run and `--nosync` parse, and each refused flag of
    /// `fossil commit` and a positional FILE exit 69 and name what is refused.
    #[test]
    /// # Panics
    /// Panics if a flag parses other than the contract says.
    fn fossil_commit_flags_parse_or_name_what_is_unsupported() {
        let args = |values: &[&str]| values.iter().map(OsString::from).collect::<Vec<_>>();
        let base = vec![
            "--repository",
            "repo",
            "--checkout",
            "work",
            "--scope",
            "shared",
            "--all-tracked",
            "--user",
            "Actor",
            "-m",
            "Short",
            "--date-override",
            "2026-11-20T00:00:01",
        ];
        let parsed = options(&args(&base), true).unwrap();
        assert_eq!(parsed.comment.as_deref().map(String::as_str), Some("Short"));
        assert!(!parsed.dry_run);
        for flags in [vec!["-n"], vec!["--dry-run"], vec!["--nosync", "-n"]] {
            let mut values = base.clone();
            values.extend(flags);
            assert!(options(&args(&values), true).unwrap().dry_run);
        }
        for twice in [["-n", "--dry-run"], ["--nosync", "--nosync"]] {
            let mut values = base.clone();
            values.extend(twice);
            assert!(
                options(&args(&values), true)
                    .err()
                    .unwrap()
                    .to_string()
                    .contains("does not know the option")
            );
        }
        // -m is --comment, so a second comment is a duplicate, and -M beside it is the
        // second kind of comment.
        let mut twice = base.clone();
        twice.extend(["--comment", "Long"]);
        assert!(
            options(&args(&twice), true)
                .err()
                .unwrap()
                .to_string()
                .contains("does not know the option")
        );
        let mut both = base.clone();
        both.extend(["-M", "-"]);
        assert_eq!(
            options(&args(&both), true).err().unwrap().to_string(),
            "commit takes --comment or --message-file, not both"
        );
        let mut file = base.clone();
        file.splice(9..11, ["-M", "-"]);
        let parsed = super::options(
            &args(&file),
            true,
            limits(),
            COMMENT_BYTES,
            &mut std::io::Cursor::new(b"piped".to_vec()),
        )
        .unwrap();
        assert_eq!(parsed.comment.as_deref().map(String::as_str), Some("piped"));
        for flag in COMMIT_REFUSED
            .iter()
            .copied()
            .chain(["--private", "FILE.txt"])
        {
            let mut values = base.clone();
            values.push(flag);
            let error = options(&args(&values), true).err().unwrap();
            assert!(crate::storage::unsupported(&*error), "{flag}");
            let named = if flag == "FILE.txt" { "FILE" } else { flag };
            assert!(
                error
                    .to_string()
                    .contains(&format!("does not support {named} ")),
                "{error}"
            );
            // Fossil also takes `--name=value`, and that form is refused by its name.
            if flag != "FILE.txt" {
                let mut values = base.clone();
                let joined = format!("{flag}=x");
                values.push(&joined);
                let error = options(&args(&values), true).err().unwrap();
                assert!(crate::storage::unsupported(&*error), "{joined}");
                assert!(
                    error
                        .to_string()
                        .contains(&format!("does not support {flag} ")),
                    "{error}"
                );
            }
        }
        // A positional argument with `=` is still a FILE.
        let mut values = base.clone();
        values.push("a=b");
        let error = options(&args(&values), true).err().unwrap();
        assert!(
            error.to_string().contains("does not support FILE "),
            "{error}"
        );
        // A value or a FILE that is not UTF-8 is refused by the name of its flag, or as
        // a FILE, and not as an unknown option.
        {
            use std::os::unix::ffi::OsStringExt;
            for (raw, named) in [
                (b"--integrate=\xff".to_vec(), "--integrate"),
                (b"--private=\xfe\xff".to_vec(), "--private"),
                (b"a\xff".to_vec(), "FILE"),
                (b"\xff=--tag".to_vec(), "FILE"),
            ] {
                let mut values = args(&base);
                values.push(OsString::from_vec(raw));
                let error = options(&values, true).err().unwrap();
                assert!(crate::storage::unsupported(&*error), "{named}");
                assert!(
                    error
                        .to_string()
                        .contains(&format!("does not support {named} ")),
                    "{error}"
                );
            }
            // A flag whose name is not UTF-8 is an unknown option, as before.
            let mut values = args(&base);
            values.push(OsString::from_vec(b"--\xff=x".to_vec()));
            let error = options(&values, true).err().unwrap();
            assert!(!crate::storage::unsupported(&*error));
            assert!(error.to_string().contains("does not know the option"));
        }
        let mut private = base.clone();
        private.push("--private");
        assert!(
            options(&args(&private), true)
                .err()
                .unwrap()
                .to_string()
                .contains("--scope private")
        );
        // Scope takes none of the flags of commit.
        for flag in ["-m", "-M", "-n", "--nosync", "--branch"] {
            let values = args(&[
                "--repository",
                "repo",
                "--checkout",
                "work",
                "--scope",
                "shared",
                "--path",
                "a",
                flag,
                "x",
            ]);
            let error = options(&values, false).err().unwrap();
            assert!(!crate::storage::unsupported(&*error), "{flag}");
        }
    }

    /// The dry run of a shared commit names each path and the comment that it would
    /// publish, and each file that it would withdraw. The dry run of a private commit
    /// names only the check-in.
    #[test]
    fn dry_run_report_names_what_would_become_public() {
        let changed = vec!["a.txt".to_owned(), "dir/b".to_owned()];
        let none: Vec<String> = Vec::new();
        assert_eq!(
            dry_run_report(
                (PathScope::Shared, None, &[]),
                "shared",
                "abc",
                None,
                (&changed, &none),
                "say \"hi\"\n"
            )
            .unwrap(),
            "PUBLISH a.txt\nPUBLISH dir/b\nPublic comment: \"say \\\"hi\\\"\\n\"\nDry run, nothing recorded: the commit would record the shared check-in abc"
        );
        // A shared commit that starts a branch names the branch first, then each tag
        // in byte order.
        let tags = vec!["v2".to_owned(), "v1".to_owned()];
        assert_eq!(
            dry_run_report(
                (PathScope::Shared, Some("feat"), &tags),
                "shared",
                "abc",
                None,
                (&none, &none),
                "x"
            )
            .unwrap(),
            "PUBLISH branch feat\nPUBLISH tag v1\nPUBLISH tag v2\nPublic comment: \"x\"\nDry run, nothing recorded: the commit would record the shared check-in abc"
        );
        assert_eq!(
            dry_run_report(
                (PathScope::Shared, Some("feat"), &[]),
                "shared",
                "abc",
                None,
                (&none, &none),
                "x"
            )
            .unwrap(),
            "PUBLISH branch feat\nPublic comment: \"x\"\nDry run, nothing recorded: the commit would record the shared check-in abc"
        );
        assert_eq!(
            dry_run_report(
                (PathScope::Private, Some("feat"), &tags),
                "private",
                "abc",
                None,
                (&changed, &none),
                "x"
            )
            .unwrap(),
            "Dry run, nothing recorded: the commit would record the private check-in abc"
        );
        let gone = vec!["old".to_owned()];
        assert_eq!(
            dry_run_report(
                (PathScope::Shared, None, &[]),
                "shared",
                "abc",
                Some("def"),
                (&changed[..1], &gone),
                "x"
            )
            .unwrap(),
            "PUBLISH a.txt\nWITHDRAW old\nPublic comment: \"x\"\nDry run, nothing recorded: the commit would record the shared check-in abc and the private check-in def"
        );
    }

    /// A shared commit says, for each file that it withdrew, that the earlier shared
    /// check-ins keep it.
    #[test]
    fn each_withdrawn_file_has_one_line() {
        assert_eq!(withdrawal_lines(&[]), "");
        assert_eq!(
            withdrawal_lines(&["a".to_owned(), "b c".to_owned()]),
            "\nNow private: a. Each earlier shared check-in, and each clone of it, still holds its shared versions\nNow private: b c. Each earlier shared check-in, and each clone of it, still holds its shared versions"
        );
    }
}
