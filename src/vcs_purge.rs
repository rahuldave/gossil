//! Remove the bytes of a path from the private commits with `gos v purge`.
//!
//! `purge files PATH... [--branch NAME | --compartment NAME...] [--dry-run | --yes]`
//! removes every version of each path from the private commits that name it, and keeps
//! each commit and its hash. Without `--branch` or `--compartment`, the commits that
//! name a path must all be of one part, the code or one compartment. `--compartment NAME`
//! names a part, `main` for the code, and may be given once for each part.
//!
//! Without `--yes` it prints the plan and changes nothing. `--dry-run` then exits 0, and a
//! purge with neither flag exits 1. `purge list` prints the record of the purges, and
//! `purge --finish` ends a wipe that another process blocked. Each form takes
//! `--repository REPO`, or else the repository of the working copy of the current
//! folder. Each PATH is a path from the root of the working copy, as
//! `purge list` prints it.
//!
//! ## Recommendations
//! The section "Remove a path from the private commits" of `docs/cli.md` is the guide,
//! with a walk in `docs/vcs.md` and `docs/tutorial.md`. Change a message here together
//! with those pages and their tests, and keep the usage in step with the help table.
use crate::storage::{LocalOwnerRepository, PurgeOutcome, PurgeRequest, PurgeScope};
use crate::vcs_open::Access;
use std::{ffi::OsString, io::Write, path::PathBuf, process::ExitCode};

/// A boxed error of a command.
type Error = Box<dyn std::error::Error>;

/// The usage of `purge`.
pub(crate) const USAGE: &str = "Usage: gossil vcs purge files PATH... [--branch NAME | --compartment NAME...] [--dry-run | --yes] [--repository REPO]\n       gossil vcs purge list [--repository REPO]\n       gossil vcs purge --finish [--repository REPO]";

/// The message of a purge whose wipe a reader of another process blocked.
pub(crate) const BLOCKED: &str = "purged, but the WAL still holds old pages; close the other gos processes and run gos v purge --finish";

/// The note of each command while the wipe of a purge is unfinished.
pub(crate) const UNWIPED_NOTE: &str = "gossil: the wipe of a purge is unfinished, so the WAL or free pages of the SQLite file may still hold the purged bytes; close the other gos processes and run gos v purge --finish";

/// The line of each plan about backups.
const BACKUPS: &str =
    "Each backup made before the purge still holds these bytes; gos v purge does not reach it.";

/// What `files` does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// Print the plan and exit 1, when neither `--dry-run` nor `--yes` is given.
    Ask,
    /// Print the plan and exit 0.
    DryRun,
    /// Purge.
    Yes,
}

/// The parsed arguments of `purge`.
#[derive(Debug, PartialEq)]
enum Request {
    /// Purge the paths, or print the plan.
    Files {
        /// The repository, or `None` for the repository of the current checkout.
        repository: Option<PathBuf>,
        /// The paths.
        paths: Vec<String>,
        /// The one branch of `--branch`, or `None`.
        branch: Option<String>,
        /// The name of each part of `--compartment`, in the order given.
        compartments: Vec<String>,
        /// What to do.
        mode: Mode,
    },
    /// Print the record.
    List {
        /// The repository, or `None` for the repository of the current checkout.
        repository: Option<PathBuf>,
    },
    /// Finish a blocked wipe.
    Finish {
        /// The repository, or `None` for the repository of the current checkout.
        repository: Option<PathBuf>,
    },
}

/// Take the value of an option.
/// # Arguments
/// * `args` - The rest of the arguments.
/// * `name` - The option, for the refusal.
/// # Returns
/// The value.
/// # Errors
/// Refuses a missing, empty or non-UTF-8 value.
fn value(args: &mut std::slice::Iter<'_, OsString>, name: &str) -> Result<String, Error> {
    match args.next().and_then(|arg| arg.to_str()) {
        Some(text) if !text.is_empty() => Ok(text.to_owned()),
        _ => Err(format!("{name} requires a value\n{USAGE}").into()),
    }
}

/// Parse the arguments of `purge`.
/// # Arguments
/// * `args` - The arguments after `purge`.
/// # Returns
/// The request, or `None` for `--help`.
/// # Errors
/// Refuses a missing or unknown form, an unknown or repeated option, `--dry-run` with
/// `--yes`, `--branch` with `--compartment`, `files` with no PATH, and an argument that
/// is not UTF-8.
fn request(args: &[OsString]) -> Result<Option<Request>, Error> {
    let mut args = args.iter();
    let form = match args.next().and_then(|arg| arg.to_str()) {
        Some(form @ ("files" | "list" | "--finish")) => form,
        Some("--help" | "-h") => return Ok(None),
        _ => return Err(USAGE.into()),
    };
    let (mut repository, mut branch, mut paths) = (None, None, Vec::new());
    let mut compartments = Vec::new();
    let (mut dry, mut yes) = (false, false);
    while let Some(arg) = args.next() {
        let text = arg.to_str().ok_or("purge arguments must be UTF-8")?;
        match text {
            "--help" | "-h" => return Ok(None),
            "--repository" if repository.is_none() => {
                repository = Some(PathBuf::from(value(&mut args, "--repository")?));
            }
            "--branch" if form == "files" && branch.is_none() => {
                branch = Some(value(&mut args, "--branch")?);
            }
            "--compartment" if form == "files" => {
                compartments.push(value(&mut args, "--compartment")?);
            }
            _ if form == "files" && text.starts_with("--compartment=") => {
                let name = &text["--compartment=".len()..];
                if name.is_empty() {
                    return Err(format!("--compartment requires a value\n{USAGE}").into());
                }
                compartments.push(name.to_owned());
            }
            "--dry-run" | "-n" if form == "files" && !dry => dry = true,
            "--yes" if form == "files" && !yes => yes = true,
            _ if form == "files" && !text.starts_with('-') => paths.push(text.to_owned()),
            _ => return Err(format!("unknown or repeated purge argument {text}\n{USAGE}").into()),
        }
    }
    Ok(Some(match form {
        "list" => Request::List { repository },
        "--finish" => Request::Finish { repository },
        _ => {
            if dry && yes {
                return Err(format!("purge takes --dry-run or --yes, not both\n{USAGE}").into());
            }
            if paths.is_empty() {
                return Err(format!("purge files needs at least one PATH\n{USAGE}").into());
            }
            if branch.is_some() && !compartments.is_empty() {
                return Err(
                    format!("purge takes --branch or --compartment, not both\n{USAGE}").into(),
                );
            }
            let mode = if yes {
                Mode::Yes
            } else if dry {
                Mode::DryRun
            } else {
                Mode::Ask
            };
            Request::Files {
                repository,
                paths,
                branch,
                compartments,
                mode,
            }
        }
    }))
}

/// Give the text of the plan.
/// # Arguments
/// * `outcome` - The plan of each path.
/// * `done` - True after the purge, false for a plan that changed nothing.
/// # Returns
/// The text, with a final newline.
fn plan_text(outcome: &PurgeOutcome, done: bool) -> String {
    let mut text = String::new();
    for plan in &outcome.plans {
        let verb = if done { "removed" } else { "would remove" };
        text.push_str(&format!(
            "purge {}: {verb} {} versions from {} private commits{}, which keep their hashes\n",
            plan.path,
            plan.hashes.len(),
            plan.commits.len(),
            parts(plan)
        ));
        for hash in &plan.hashes {
            text.push_str(&format!("  version {hash}\n"));
        }
        for commit in &plan.commits {
            text.push_str(&format!("  commit  {commit}\n"));
        }
        if let Some(empty) = &plan.empty {
            text.push_str(&format!(
                "  keeps the empty version {empty}, which holds no byte\n"
            ));
        }
    }
    text.push_str(BACKUPS);
    text.push('\n');
    text
}

/// Name the compartments of a plan, after the count of its commits.
/// # Arguments
/// * `plan` - The plan of one path.
/// # Returns
/// Nothing for the code alone, or a text such as ` of the compartment agent` or
/// ` of the code and the compartment agent`.
fn parts(plan: &crate::storage::PurgePlan) -> String {
    if plan.compartments.is_empty() {
        return String::new();
    }
    let mut names: Vec<String> = plan
        .code
        .then(|| "the code".to_owned())
        .into_iter()
        .collect();
    names.extend(
        plan.compartments
            .iter()
            .map(|name| format!("the compartment {name}")),
    );
    format!(" of {}", names.join(" and "))
}

/// Give the message of the wipe after a committed purge.
///
/// The purge is committed whatever the wipe gives, so a failed or blocked wipe only
/// leaves the row `gossil-purge-unwiped` and names `gos v purge --finish`.
/// # Arguments
/// * `wiped` - The result of the wipe, which is `Some(true)` when it emptied the WAL.
/// # Returns
/// `None` after a finished wipe, or the message of exit status 1.
fn after_purge(wiped: Result<Option<bool>, Error>) -> Option<String> {
    match wiped {
        Ok(Some(true) | None) => None,
        Ok(Some(false)) => Some(BLOCKED.to_owned()),
        Err(error) => Some(format!(
            "purged, but the wipe of the WAL and of the free pages failed: {error}; run gos v purge --finish"
        )),
    }
}

/// Run `gos v purge`.
/// # Arguments
/// * `args` - The arguments after `purge`.
/// # Returns
/// 0 after a purge, a dry run, the list or a finished wipe. 1 after a plan without
/// `--yes` or `--dry-run`, or a purge or `--finish` that a reader blocked.
/// # Errors
/// Gives the refusals of the parser, of the plan, of the admission and of the write,
/// and output failures.
/// # Panics
/// Panics if called from an already running Tokio runtime.
pub(crate) fn run(args: &[OsString]) -> Result<ExitCode, Error> {
    let Some(request) = request(args)? else {
        std::io::stdout()
            .lock()
            .write_all(format!("{USAGE}\n").as_bytes())?;
        return Ok(ExitCode::SUCCESS);
    };
    let repository = match &request {
        Request::Files { repository, .. }
        | Request::List { repository }
        | Request::Finish { repository } => crate::vcs_open::repository_of(repository.clone())?,
    };
    let runtime = tokio::runtime::Builder::new_current_thread().build()?;
    let locked = |error: &Error| crate::vcs_open::is_locked(&**error);
    let limits = crate::vcs_open::limits();
    let mut out = std::io::stdout().lock();
    match request {
        Request::List { .. } => {
            let entries = runtime.block_on(crate::vcs_open::retry_locked(
                || {
                    let repository = repository.clone();
                    async move {
                        let mut owner =
                            crate::vcs_open::open_owner(&repository, limits, Access::Read).await?;
                        Ok::<_, Error>(owner.purge_list(limits).await?)
                    }
                },
                locked,
            ))?;
            let mut text = String::new();
            for entry in entries {
                text.push_str(&format!(
                    "{} {} {}\n",
                    entry.hash, entry.purged_at, entry.path
                ));
            }
            out.write_all(text.as_bytes())?;
            Ok(ExitCode::SUCCESS)
        }
        Request::Finish { .. } => {
            let finished = runtime.block_on(crate::vcs_open::retry_locked(
                || {
                    let repository = repository.clone();
                    async move {
                        let mut owner = LocalOwnerRepository::open(&repository, limits).await?;
                        Ok::<_, Error>(owner.finish_purge(true).await?)
                    }
                },
                locked,
            ))?;
            match finished {
                None => {
                    out.write_all(b"no wipe of a purge is unfinished\n")?;
                    Ok(ExitCode::SUCCESS)
                }
                Some(true) => {
                    out.write_all(b"the wipe of the purge is finished; the WAL is empty\n")?;
                    Ok(ExitCode::SUCCESS)
                }
                Some(false) => {
                    eprintln!(
                        "the WAL still holds old pages; close the other gos processes and run gos v purge --finish again"
                    );
                    Ok(ExitCode::FAILURE)
                }
            }
        }
        Request::Files {
            paths,
            branch,
            compartments,
            mode,
            ..
        } => {
            let apply = mode == Mode::Yes;
            // Only the transaction is retried after a lock timeout. Once it committed,
            // the purge is done, and the wipe after it never runs the purge again.
            let (mut owner, outcome) = runtime.block_on(crate::vcs_open::retry_locked(
                || {
                    let (repository, paths, branch, compartments) = (
                        repository.clone(),
                        paths.clone(),
                        branch.clone(),
                        compartments.clone(),
                    );
                    async move {
                        // A plan only reads. A purge tries an unfinished wipe first, as each
                        // write does, and runs its own wipe after its write.
                        let access = if apply { Access::Write } else { Access::Read };
                        let mut owner =
                            crate::vcs_open::open_owner(&repository, limits, access).await?;
                        let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
                        let compartments: Vec<&str> =
                            compartments.iter().map(String::as_str).collect();
                        let request = PurgeRequest {
                            paths: &paths,
                            scope: match (branch.as_deref(), compartments.is_empty()) {
                                (Some(branch), _) => PurgeScope::Branch(branch),
                                (None, true) => PurgeScope::Alone,
                                (None, false) => PurgeScope::Parts(&compartments),
                            },
                            apply,
                        };
                        let outcome = owner
                            .purge_files(request, limits, crate::vcs_open::tracking_limits())
                            .await?;
                        Ok::<_, Error>((owner, outcome))
                    }
                },
                locked,
            ))?;
            out.write_all(plan_text(&outcome, apply).as_bytes())?;
            match mode {
                Mode::DryRun => Ok(ExitCode::SUCCESS),
                Mode::Ask => {
                    eprintln!(
                        "purge changed nothing: run it again with --yes to purge, or with --dry-run to only print the plan"
                    );
                    Ok(ExitCode::FAILURE)
                }
                Mode::Yes => {
                    let wiped = runtime.block_on(owner.finish_purge(true));
                    Ok(match after_purge(wiped.map_err(Into::into)) {
                        None => ExitCode::SUCCESS,
                        Some(message) => {
                            eprintln!("{message}");
                            ExitCode::FAILURE
                        }
                    })
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Turn string slices into arguments.
    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    /// Each form parses, and every other form is refused.
    #[test]
    fn purge_parses_each_form() {
        assert_eq!(
            request(&args(&["files", "a", "b", "--branch", "x", "--yes"]))
                .unwrap()
                .unwrap(),
            Request::Files {
                repository: None,
                paths: vec!["a".into(), "b".into()],
                branch: Some("x".into()),
                compartments: Vec::new(),
                mode: Mode::Yes,
            }
        );
        assert_eq!(
            request(&args(&[
                "files",
                "a",
                "--compartment",
                "agent",
                "--compartment=main",
                "-n"
            ]))
            .unwrap()
            .unwrap(),
            Request::Files {
                repository: None,
                paths: vec!["a".into()],
                branch: None,
                compartments: vec!["agent".into(), "main".into()],
                mode: Mode::DryRun,
            }
        );
        assert_eq!(
            request(&args(&["files", "a", "--dry-run", "--repository", "r"]))
                .unwrap()
                .unwrap(),
            Request::Files {
                repository: Some(PathBuf::from("r")),
                paths: vec!["a".into()],
                branch: None,
                compartments: Vec::new(),
                mode: Mode::DryRun,
            }
        );
        assert!(matches!(
            request(&args(&["files", "a"])).unwrap().unwrap(),
            Request::Files {
                mode: Mode::Ask,
                ..
            }
        ));
        assert_eq!(
            request(&args(&["list"])).unwrap().unwrap(),
            Request::List { repository: None }
        );
        assert_eq!(
            request(&args(&["--finish", "--repository", "r"]))
                .unwrap()
                .unwrap(),
            Request::Finish {
                repository: Some(PathBuf::from("r"))
            }
        );
        assert_eq!(request(&args(&["--help"])).unwrap(), None);
        assert_eq!(request(&args(&["files", "a", "-h"])).unwrap(), None);
        for bad in [
            &[][..],
            &["frob"],
            &["files"],
            &["files", "a", "--dry-run", "--yes"],
            &["files", "a", "--yes", "--yes"],
            &["files", "a", "--branch"],
            &["list", "a"],
            &["list", "--yes"],
            &["--finish", "--branch", "x"],
            &["files", "a", "--frob"],
            &["files", "a", "--compartment"],
            &["files", "a", "--compartment="],
            &["files", "a", "--compartment", "k", "--branch", "x"],
            &["list", "--compartment", "k"],
        ] {
            assert!(request(&args(bad)).is_err(), "{bad:?}");
        }
    }

    /// The plan names each version and commit, and the backups.
    #[test]
    fn the_plan_names_versions_commits_and_backups() {
        let outcome = PurgeOutcome {
            plans: vec![crate::storage::PurgePlan {
                path: "p".into(),
                hashes: vec!["h".into()],
                commits: vec!["c".into()],
                empty: Some("e".into()),
                compartments: Vec::new(),
                code: true,
            }],
        };
        let text = plan_text(&outcome, false);
        assert!(text.starts_with("purge p: would remove 1 versions from 1 private commits"));
        assert!(text.contains("  version h\n  commit  c\n"));
        assert!(text.contains("  keeps the empty version e, which holds no byte\n"));
        assert!(text.ends_with(&format!("{BACKUPS}\n")));
        assert!(plan_text(&outcome, true).contains("removed 1 versions"));
        let mut both = outcome.plans[0].clone();
        both.compartments = vec!["agent".into()];
        assert_eq!(parts(&both), " of the code and the compartment agent");
        both.code = false;
        assert_eq!(parts(&both), " of the compartment agent");
    }

    /// A committed purge stays committed. A blocked wipe and a failed wipe each exit 1
    /// and name `gos v purge --finish`, and only a finished wipe exits 0.
    #[test]
    fn a_failed_wipe_after_the_commit_names_finish() {
        assert_eq!(after_purge(Ok(Some(true))), None);
        assert_eq!(after_purge(Ok(None)), None);
        assert_eq!(after_purge(Ok(Some(false))).as_deref(), Some(BLOCKED));
        let failed = after_purge(Err("database is locked".into())).unwrap();
        assert!(failed.starts_with("purged, but the wipe"), "{failed}");
        assert!(failed.contains("database is locked"), "{failed}");
        assert!(failed.ends_with("run gos v purge --finish"), "{failed}");
    }
}
