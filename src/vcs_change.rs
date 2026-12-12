//! Start the change of a task, and show a change, with `gos v change`.
//!
//! `change start task:ID [--path PATH]` names the forward change of a task (decisions 1
//! and 2 of the compartment addressing amendment, section "The issue as the forward
//! name"). It finds the source of PATH, which is the current folder by default. The source
//! is the registered Git worktree whose root holds PATH, or else the working copy of the
//! current folder. It then
//! calls [`crate::storage::LocalOwnerRepository::start_change`], which in one transaction
//! makes the implicit private change of the task for that source, or takes its one live
//! change, and makes it the current change of the location. With two or more live
//! changes it writes nothing and lists their keys.
//!
//! `change show CHANGE` prints the key, the task and the source of one change, and the line
//! `points: none yet`. CHANGE is a change key or a unique prefix of one, or `task:ID`, which
//! names the one live change of the task for the source of PATH. The text output is
//! provisional.
//!
//! The exit statuses are these:
//! - 64 for a usage error;
//! - 69 for a planned subcommand or option that this build does not have;
//! - 74 for an I/O or storage failure;
//! - 78 for an unknown task or change, a task or a prefix with two or more matches, a PATH
//!   that no source holds, a Git worktree that no longer matches its registration, and a
//!   repository that no command can use.
//!
//! ## Recommendations
//! Keep the usage in step with the help table, and the printed lines in step with the
//! user guides.
use crate::product::issue::IssueFailure;
use crate::storage::{ChangeEntry, ChangeQuery, ChangeSource, ChangeStarted, SourceEntry};
use std::{ffi::OsString, io::Write, path::Path, path::PathBuf};

/// The usage of `change`.
pub(crate) const USAGE: &str = "Usage: gossil vcs change start task:ID [--path PATH] [--repository REPO]\n       gossil vcs change show CHANGE|task:ID [--path PATH] [--repository REPO]";

/// The prefix of an argument that names a task.
const TASK: &str = "task:";

/// The parsed arguments of `change`.
#[derive(Debug, PartialEq)]
enum Request {
    /// Print the usage.
    Help,
    /// Start the change of a task.
    Start {
        /// The repository, or `None` for the repository of the current checkout.
        repository: Option<PathBuf>,
        /// The ID or the prefix of the task.
        task: String,
        /// The path of the source, or `None` for the current folder.
        path: Option<PathBuf>,
    },
    /// Show one change.
    Show {
        /// The repository, or `None` for the repository of the current checkout.
        repository: Option<PathBuf>,
        /// A change key or a prefix of one, or `task:` and a task.
        change: String,
        /// The path of the source, or `None` for the current folder.
        path: Option<PathBuf>,
    },
}

/// Build a usage failure.
/// # Arguments
/// * `what` - The problem.
/// # Returns
/// The failure with status 64 and the usage.
fn usage(what: &str) -> IssueFailure {
    IssueFailure::new(64, format!("gossil: {what}\n{USAGE}"))
}

/// Check that a text is a Gest ID or a prefix of one.
/// # Arguments
/// * `text` - The text.
/// # Returns
/// Whether it has 1 to 32 letters from `k` to `z`.
fn is_id(text: &str) -> bool {
    !text.is_empty() && text.len() <= 32 && text.bytes().all(|byte| (b'k'..=b'z').contains(&byte))
}

/// Parse the arguments of `change`.
/// # Arguments
/// * `args` - The arguments after `change`.
/// # Returns
/// The request.
/// # Errors
/// Refuses a missing or unknown subcommand, an unknown or repeated option, and a missing
/// value or argument, with status 64. Also refuses with status 64 a task or a change that
/// is not a Gest ID or a prefix of one, and an argument that is not UTF-8.
fn request(args: &[OsString]) -> Result<Request, IssueFailure> {
    let mut args = args.iter();
    let verb = match args.next().and_then(|arg| arg.to_str()) {
        Some(verb @ ("start" | "show")) => verb,
        Some("--help" | "-h") => return Ok(Request::Help),
        Some(other @ ("bind" | "new" | "describe" | "done" | "link")) => {
            return Err(IssueFailure::new(
                69,
                format!("gossil: change {other} is not available in this build"),
            ));
        }
        _ => return Err(usage("change needs the subcommand start or show")),
    };
    let (mut repository, mut path, mut name) = (None, None, None);
    while let Some(arg) = args.next() {
        let text = arg
            .to_str()
            .ok_or_else(|| usage("change arguments must be UTF-8"))?;
        if matches!(text, "--help" | "-h") {
            return Ok(Request::Help);
        }
        let slot = match text {
            "--repository" => &mut repository,
            "--path" => &mut path,
            "--at" if verb == "show" => {
                return Err(IssueFailure::new(
                    69,
                    "gossil: change show --at is not available in this build",
                ));
            }
            _ if !text.starts_with('-') && name.is_none() => {
                name = Some(text.to_owned());
                continue;
            }
            _ => return Err(usage(&format!("unknown change argument {text}"))),
        };
        if slot.is_some() {
            return Err(usage(&format!("{text} is given twice")));
        }
        let value = args
            .next()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| usage(&format!("{text} needs a value")))?;
        *slot = Some(PathBuf::from(value));
    }
    let name = name.ok_or_else(|| {
        usage(&format!(
            "change {verb} needs {}",
            if verb == "start" { "task:ID" } else { "CHANGE" }
        ))
    })?;
    match (verb, name.strip_prefix(TASK)) {
        ("start", Some(task)) | ("show", Some(task)) if is_id(task) => {}
        ("start", _) => {
            return Err(usage(&format!(
                "change start takes task:ID, where ID is a task ID or a prefix of one, not {name}"
            )));
        }
        (_, None) if is_id(&name) => {}
        _ => {
            return Err(usage(&format!(
                "change show takes a change key, a prefix of one, or task:ID, not {name}"
            )));
        }
    }
    Ok(match verb {
        "start" => Request::Start {
            repository,
            task: name[TASK.len()..].to_owned(),
            path,
        },
        _ => Request::Show {
            repository,
            change: name,
            path,
        },
    })
}

/// Map an error of the storage or of the runtime to a failure.
/// # Arguments
/// * `error` - The error.
/// # Returns
/// The failure of [`IssueFailure::from_error`].
fn failure_of<E: std::error::Error + 'static>(error: E) -> IssueFailure {
    IssueFailure::from_error(&error)
}

/// Map an error of a selection or an admission to a failure.
/// # Arguments
/// * `error` - The error.
/// # Returns
/// The failure of [`IssueFailure::from_error`].
fn boxed_failure(error: Box<dyn std::error::Error>) -> IssueFailure {
    IssueFailure::from_error(&*error)
}

/// Build a failure with status 78.
/// # Arguments
/// * `what` - The problem.
/// # Returns
/// The failure.
fn refused(what: impl std::fmt::Display) -> IssueFailure {
    IssueFailure::new(78, format!("gossil: {what}"))
}

/// The source that PATH names, with the words that name it in the output.
struct Found {
    /// The source and its location.
    source: ChangeSource,
    /// The words of the source, such as `git web (ID)` or `native`.
    words: String,
}

/// Check that a registered Git location still is the worktree that `source add` read.
///
/// The root must keep its device and inode, and open as a Git worktree with that root.
/// The worktree must keep its common Git directory and the object format of the entry, and
/// hold one anchor commit of the entry.
/// # Arguments
/// * `entry` - The registry entry.
/// * `root` - The root of the location.
/// * `location` - The location.
/// # Returns
/// Success when each fact holds.
/// # Errors
/// Refuses the first fact that differs, with status 78.
fn check_location(
    entry: &SourceEntry,
    root: &Path,
    location: &crate::storage::SourceLocation,
) -> Result<(), IssueFailure> {
    use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
    let stale = |why: &str| {
        refused(format!(
            "the Git worktree {} of the registry entry {} ({}) {why}; this build cannot bind a moved worktree again",
            root.display(),
            entry.registry_id,
            entry.label
        ))
    };
    let meta = std::fs::metadata(root).map_err(|_| stale("cannot be read"))?;
    if meta.dev().to_string() != location.device || meta.ino().to_string() != location.inode {
        return Err(stale(
            "is another folder than the one that source add registered",
        ));
    }
    let git = crate::git_reader::GitRepository::open(root, crate::git_reader::Limits::STANDARD)
        .map_err(|error| {
            stale(&format!(
                "is no Git worktree that this build reads: {error}"
            ))
        })?;
    let format = git.object_format().name();
    if git.worktree() != root
        || crate::storage::to_hex(git.common_dir().as_os_str().as_bytes())
            != location.common_dir_hex
        || entry.object_format.as_deref() != Some(format)
    {
        return Err(stale("has another root, Git directory or object format"));
    }
    let held = entry.anchors.iter().any(|anchor| {
        crate::git_reader::GitObjectId::from_hex(git.object_format(), anchor)
            .and_then(|id| git.object_kind(&id))
            .is_ok_and(|kind| kind == crate::git_reader::ObjectKind::Commit)
    });
    if !held {
        return Err(stale("holds no anchor commit of the entry"));
    }
    Ok(())
}

/// Find the source of PATH.
///
/// A registered Git worktree whose root holds PATH is the source, the deepest one when
/// several do. Otherwise the working copy of the command is the source when its root holds
/// PATH and no `.git` is at that root.
/// # Arguments
/// * `entries` - The registry entries.
/// * `checkout` - The checkout ID of the working copy.
/// * `working` - The root of the working copy.
/// * `path` - The path of the command, or `None` for the current folder.
/// # Returns
/// The source.
/// # Errors
/// Refuses with status 74 a PATH that cannot be read. Refuses with status 78 a PATH that
/// no source holds, a Git worktree that changed and a working copy beside `.git`.
fn find_source(
    entries: &[SourceEntry],
    checkout: &str,
    working: &Path,
    path: Option<&Path>,
) -> Result<Found, IssueFailure> {
    let given = match path {
        Some(path) => path.to_path_buf(),
        None => std::env::current_dir().map_err(failure_of)?,
    };
    let path = std::fs::canonicalize(&given).map_err(|error| {
        IssueFailure::new(
            74,
            format!("gossil: --path {} cannot be read: {error}", given.display()),
        )
    })?;
    let mut best: Option<(&SourceEntry, &crate::storage::SourceLocation, PathBuf)> = None;
    let roots = entries
        .iter()
        .filter(|entry| entry.backend == "git")
        .flat_map(|entry| {
            entry
                .locations
                .iter()
                .filter_map(move |location| Some((entry, location, location.root_path()?)))
        });
    for (entry, location, root) in roots {
        let deeper = best
            .as_ref()
            .is_none_or(|(_, _, held)| root.components().count() > held.components().count());
        if path.starts_with(&root) && deeper {
            best = Some((entry, location, root));
        }
    }
    if let Some((entry, location, root)) = best {
        check_location(entry, &root, location)?;
        return Ok(Found {
            source: ChangeSource::Git {
                registry_id: entry.registry_id.clone(),
                location_id: location.location_id.clone(),
            },
            words: format!("git {} ({})", entry.label, entry.registry_id),
        });
    }
    if !path.starts_with(working) {
        return Err(refused(format!(
            "no source holds {}: it is in no registered Git worktree and not in the working copy at {}",
            path.display(),
            working.display()
        )));
    }
    if std::fs::symlink_metadata(working.join(".git")).is_ok() {
        return Err(refused(format!(
            "the working copy at {} holds .git, so its source is that Git repository; register it with gos v source add --backend git --path {} --label NAME",
            working.display(),
            working.display()
        )));
    }
    Ok(Found {
        source: ChangeSource::Native {
            checkout_id: checkout.to_owned(),
        },
        words: "native".to_owned(),
    })
}

/// Find the one task that an ID or a prefix names.
/// # Arguments
/// * `owner` - The open repository.
/// * `prefix` - The ID or the prefix.
/// # Returns
/// The full Gest ID.
/// # Errors
/// Refuses no match and two or more matches with status 78, and the refusals of the read.
async fn full_task(
    owner: &mut crate::storage::LocalOwnerRepository,
    prefix: &str,
) -> Result<String, IssueFailure> {
    match owner
        .find_task(prefix, crate::vcs_open::limits())
        .await
        .map_err(failure_of)?
    {
        crate::storage::IssueMatch::One(id) => Ok(id),
        crate::storage::IssueMatch::None => Err(refused(format!("no task has the ID {prefix}"))),
        crate::storage::IssueMatch::Many(count) => Err(refused(format!(
            "{count} tasks have an ID that starts with {prefix}; give more of the ID"
        ))),
    }
}

/// What `change start` did, with the words of its output.
struct Started {
    /// What the write did.
    started: ChangeStarted,
    /// The full Gest ID of the task.
    task: String,
    /// The words of the source.
    source: String,
}

/// Start the change of a task in one transaction.
/// # Arguments
/// * `repository` - The repository.
/// * `checkout` - The checkout of the current folder.
/// * `task` - The ID or the prefix of the task.
/// * `path` - The path of the source.
/// # Returns
/// What the command did.
/// # Errors
/// Gives the refusals of [`full_task`], [`find_source`] and the write.
async fn start(
    repository: PathBuf,
    checkout: String,
    task: &str,
    path: Option<&Path>,
) -> Result<Started, IssueFailure> {
    let (mut owner, view) = crate::vcs_open::admit_existing(repository, checkout)
        .await
        .map_err(boxed_failure)?;
    let limits = crate::product::issue::limits();
    let task = full_task(&mut owner, task).await?;
    let entries = owner
        .source_entries(limits.admission)
        .await
        .map_err(failure_of)?;
    let found = find_source(&entries, &view.checkout_id, &view.registered_root, path)?;
    let login = crate::product::issue::login()?;
    let now = crate::product::issue::creation("change start")?;
    let key = crate::gest_model::primitives::Id::new().to_string();
    let relation = crate::gest_model::primitives::Id::new().to_string();
    let started = owner
        .start_change(
            crate::storage::ChangeStart {
                task: &task,
                source: &found.source,
                key: &key,
                ticket: &now.ticket_id,
                relation: &relation,
                date: now.date,
                stamp: &now.stamp,
                user: &login,
            },
            limits,
        )
        .await
        .map_err(failure_of)?;
    Ok(Started {
        started,
        task,
        source: found.words,
    })
}

/// Read the changes that CHANGE names.
/// # Arguments
/// * `repository` - The repository.
/// * `checkout` - The checkout of the current folder.
/// * `change` - A change key or a prefix of one, or `task:ID`.
/// * `path` - The path of the source, for `task:ID`.
/// # Returns
/// The changes, and the full Gest ID of the task for `task:ID`.
/// # Errors
/// Gives the refusals of [`full_task`], [`find_source`] and the read.
async fn show(
    repository: PathBuf,
    checkout: String,
    change: &str,
    path: Option<&Path>,
) -> Result<(Vec<ChangeEntry>, Option<String>), IssueFailure> {
    let (mut owner, view) = crate::vcs_open::admit_existing_read(repository, checkout)
        .await
        .map_err(boxed_failure)?;
    let limits = crate::vcs_open::limits();
    match change.strip_prefix(TASK) {
        None => Ok((
            owner
                .find_changes(ChangeQuery::Key(change), limits)
                .await
                .map_err(failure_of)?,
            None,
        )),
        Some(task) => {
            let task = full_task(&mut owner, task).await?;
            let entries = owner.source_entries(limits).await.map_err(failure_of)?;
            let found = find_source(&entries, &view.checkout_id, &view.registered_root, path)?;
            let changes = owner
                .find_changes(
                    ChangeQuery::Task {
                        task: &task,
                        source: &found.source,
                    },
                    limits,
                )
                .await
                .map_err(failure_of)?;
            Ok((changes, Some(task)))
        }
    }
}

/// Give the words of the source of a change.
/// # Arguments
/// * `entry` - The change.
/// # Returns
/// `git LABEL (ID)`, or `native`.
fn source_words(entry: &ChangeEntry) -> String {
    match &entry.label {
        Some(label) if entry.backend == "git" => format!("git {label} ({})", entry.repository_id),
        _ if entry.backend == "git" => format!("git ({})", entry.repository_id),
        _ => "native".to_owned(),
    }
}

/// Give the text of `change show`.
/// # Arguments
/// * `entry` - The change.
/// # Returns
/// One field on each line.
fn shown(entry: &ChangeEntry) -> String {
    let mut text = format!("change: {}\n", entry.key);
    for task in &entry.tasks {
        text.push_str(&format!("task: {task}\n"));
    }
    text.push_str(&format!(
        "source: {}\nprivacy: private\npoints: none yet\n",
        source_words(entry)
    ));
    text
}

/// Give the refusal of two or more changes.
/// # Arguments
/// * `what` - What names them.
/// * `keys` - Their keys.
/// # Returns
/// The failure with status 78, with one key on each line.
fn several(what: &str, keys: &[String]) -> IssueFailure {
    let mut text = format!(
        "gossil: {what} names {} changes; give one change key:",
        keys.len()
    );
    for key in keys {
        text.push_str(&format!("\n  {key}"));
    }
    IssueFailure::new(78, text)
}

/// Give the text of `change start`.
/// # Arguments
/// * `done` - What the command did.
/// # Returns
/// The text to print.
/// # Errors
/// Refuses two or more live changes with status 78.
fn started_text(done: Started) -> Result<String, IssueFailure> {
    match done.started {
        ChangeStarted::Made(key) => Ok(format!(
            "made the change {key} for the task {}, source {}, private\ncurrent change: {key}\n",
            done.task, done.source
        )),
        ChangeStarted::Current(key) => Ok(format!(
            "the task {} has the change {key}, source {}\ncurrent change: {key}\n",
            done.task, done.source
        )),
        ChangeStarted::Several(keys) => Err(several(
            &format!("the task {} with the source {}", done.task, done.source),
            &keys,
        )),
    }
}

/// Give the text of `change show`.
/// # Arguments
/// * `found` - The changes that CHANGE names.
/// * `task` - The full Gest ID of the task for `task:ID`.
/// * `change` - CHANGE as given.
/// # Returns
/// The text of the one change.
/// # Errors
/// Refuses no change and two or more changes with status 78.
fn show_text(
    found: &[ChangeEntry],
    task: Option<String>,
    change: &str,
) -> Result<String, IssueFailure> {
    match (found, task) {
        ([one], _) => Ok(shown(one)),
        ([], Some(task)) => Err(refused(format!(
            "the task {task} has no live change for this source; gos v change start task:{task} starts one"
        ))),
        ([], None) => Err(refused(format!(
            "no change has a key that starts with {change}"
        ))),
        (many, _) => Err(several(
            change,
            &many
                .iter()
                .map(|entry| entry.key.clone())
                .collect::<Vec<_>>(),
        )),
    }
}

/// Run one attempt of the command, once more after a lock timeout.
/// # Arguments
/// * `request` - The parsed request.
/// # Returns
/// The text to print.
/// # Errors
/// Gives the refusals of each step.
fn execute(request: Request) -> Result<String, IssueFailure> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .map_err(failure_of)?;
    let locked = |failure: &IssueFailure| failure.locked;
    match request {
        Request::Help => Ok(format!("{USAGE}\n")),
        Request::Start {
            repository,
            task,
            path,
        } => {
            let (repository, checkout) =
                crate::vcs_open::infer_selection(repository, None).map_err(boxed_failure)?;
            let done = runtime.block_on(crate::vcs_open::retry_locked(
                || start(repository.clone(), checkout.clone(), &task, path.as_deref()),
                locked,
            ))?;
            started_text(done)
        }
        Request::Show {
            repository,
            change,
            path,
        } => {
            let (repository, checkout) =
                crate::vcs_open::infer_selection(repository, None).map_err(boxed_failure)?;
            let (found, task) = runtime.block_on(crate::vcs_open::retry_locked(
                || {
                    show(
                        repository.clone(),
                        checkout.clone(),
                        &change,
                        path.as_deref(),
                    )
                },
                locked,
            ))?;
            show_text(&found, task, &change)
        }
    }
}

/// Run `gos v change`.
/// # Arguments
/// * `args` - The arguments after `change`.
/// # Returns
/// Exit status 0, or the status of the failure.
/// # Panics
/// Panics if called from an already running Tokio runtime.
pub(crate) fn run(args: &[OsString]) -> std::process::ExitCode {
    let result = request(args).and_then(execute).and_then(|text| {
        let mut out = std::io::stdout().lock();
        out.write_all(text.as_bytes())
            .and_then(|()| out.flush())
            .map_err(|error| IssueFailure::new(74, format!("gossil: stdout failed: {error}")))
    });
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(failure) => failure.exit(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build arguments.
    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    #[test]
    fn change_parses_start_and_show() {
        assert_eq!(
            request(&args(&["start", "task:kkk", "--path", "web"])).unwrap(),
            Request::Start {
                repository: None,
                task: "kkk".into(),
                path: Some(PathBuf::from("web")),
            }
        );
        assert_eq!(
            request(&args(&["show", "kkq", "--repository", "r.fossil"])).unwrap(),
            Request::Show {
                repository: Some(PathBuf::from("r.fossil")),
                change: "kkq".into(),
                path: None,
            }
        );
        assert_eq!(
            request(&args(&["show", "task:kkq"])).unwrap(),
            Request::Show {
                repository: None,
                change: "task:kkq".into(),
                path: None,
            }
        );
        assert_eq!(request(&args(&["-h"])).unwrap(), Request::Help);
        assert_eq!(request(&args(&["start", "--help"])).unwrap(), Request::Help);
    }

    #[test]
    fn change_refuses_bad_arguments() {
        for (bad, status) in [
            (vec![], 64),
            (vec!["frob"], 64),
            (vec!["bind"], 69),
            (vec!["done"], 69),
            (vec!["start"], 64),
            (vec!["start", "kkk"], 64),
            (vec!["start", "task:"], 64),
            (vec!["start", "task:abc"], 64),
            (vec!["start", "task:kkk", "--path"], 64),
            (vec!["start", "task:kkk", "--path", ""], 64),
            (vec!["start", "task:kkk", "--path", "a", "--path", "b"], 64),
            (vec!["start", "task:kkk", "task:lll"], 64),
            (vec!["start", "task:kkk", "--frob"], 64),
            (vec!["show"], 64),
            (vec!["show", "ABC"], 64),
            (vec!["show", "kkk", "--at", "x"], 69),
        ] {
            let failure = request(&args(&bad)).unwrap_err();
            assert_eq!(failure.status, status, "{bad:?}");
        }
    }

    #[test]
    fn show_prints_the_fields_and_no_points() {
        let entry = ChangeEntry {
            key: "kkkk".into(),
            ticket: "ab".into(),
            backend: "git".into(),
            repository_id: "llll".into(),
            label: Some("web".into()),
            tasks: vec!["mmmm".into()],
        };
        assert_eq!(
            shown(&entry),
            "change: kkkk\ntask: mmmm\nsource: git web (llll)\nprivacy: private\npoints: none yet\n"
        );
        let native = ChangeEntry {
            backend: "native".into(),
            label: None,
            ..entry.clone()
        };
        assert!(shown(&native).contains("source: native\n"));
        let unlabelled = ChangeEntry {
            label: None,
            ..entry
        };
        assert_eq!(source_words(&unlabelled), "git (llll)");
        let failure = several("task:kkk", &["kq".into(), "kr".into()]);
        assert_eq!(failure.status, 78);
        assert!(
            failure
                .message
                .ends_with("give one change key:\n  kq\n  kr")
        );
    }

    /// Show prints one change, and refuses none and two with status 78.
    #[test]
    fn show_text_gives_one_change_or_a_refusal() {
        let entry = ChangeEntry {
            key: "kkkq".into(),
            ticket: "ab".into(),
            backend: "native".into(),
            repository_id: "llll".into(),
            label: None,
            tasks: vec!["mmmm".into()],
        };
        let other = ChangeEntry {
            key: "kkkr".into(),
            ..entry.clone()
        };
        assert_eq!(
            show_text(std::slice::from_ref(&entry), None, "kkk").unwrap(),
            shown(&entry)
        );
        let many = show_text(&[entry, other], None, "kkk").unwrap_err();
        assert_eq!(many.status, 78);
        assert!(
            many.message
                .starts_with("gossil: kkk names 2 changes; give one change key:\n  kkkq\n  kkkr"),
            "{}",
            many.message
        );
        let none = show_text(&[], Some("mmmm".into()), "task:mm").unwrap_err();
        assert!(none.message.contains("gos v change start task:mmmm"));
        let none = show_text(&[], None, "kkk").unwrap_err();
        assert!(
            none.message
                .contains("no change has a key that starts with kkk")
        );
    }

    /// Start prints the change that it made or took, and refuses two live changes.
    #[test]
    fn started_text_names_the_change_or_refuses_several() {
        let done = |started| Started {
            started,
            task: "mmmm".into(),
            source: "native".into(),
        };
        assert_eq!(
            started_text(done(ChangeStarted::Made("kkkq".into()))).unwrap(),
            "made the change kkkq for the task mmmm, source native, private\ncurrent change: kkkq\n"
        );
        assert_eq!(
            started_text(done(ChangeStarted::Current("kkkq".into()))).unwrap(),
            "the task mmmm has the change kkkq, source native\ncurrent change: kkkq\n"
        );
        let several = started_text(done(ChangeStarted::Several(vec![
            "kkkq".into(),
            "kkkr".into(),
        ])))
        .unwrap_err();
        assert_eq!(several.status, 78);
        assert!(several.message.starts_with(
            "gossil: the task mmmm with the source native names 2 changes; give one change key:"
        ));
    }

    /// Help prints the usage, an argument that is not UTF-8 is refused, and the errors of
    /// the storage and of the runtime keep their status.
    #[test]
    fn help_bad_bytes_and_errors() {
        use std::os::unix::ffi::OsStringExt;
        assert_eq!(execute(Request::Help).unwrap(), format!("{USAGE}\n"));
        let bad = vec![
            OsString::from("start"),
            OsString::from_vec(vec![b't', 0xff]),
        ];
        let failure = request(&bad).unwrap_err();
        assert_eq!(failure.status, 64);
        assert!(failure.message.contains("must be UTF-8"));
        let io = std::io::Error::other("gone");
        assert_eq!(
            failure_of(io).status,
            IssueFailure::from_error(&std::io::Error::other("gone")).status
        );
        let boxed: Box<dyn std::error::Error> = Box::new(std::io::Error::other("gone"));
        assert_eq!(
            boxed_failure(boxed).status,
            IssueFailure::from_error(&std::io::Error::other("gone")).status
        );
    }
}
