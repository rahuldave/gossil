//! Start, make, describe and finish a change, and bind a Git commit to it, with `gos v change`.
//! The same group links or withdraws a point by hand, shows a change, and prints or installs
//! the post-commit hook.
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
//! `change new [--title TEXT] [-m TEXT|-M FILE]` makes a change with no task for the source of
//! PATH, and makes it the current change (step 9, slice 1). `change describe CHANGE` sets the
//! title, the body or both of a change, as one private ticket change. `change done CHANGE`
//! writes the final done mark of a change, with an `implements` link to each of its tasks when
//! it has a version, and clears each current change that names it. It closes no task. The
//! three commands call [`crate::storage::LocalOwnerRepository::new_change`],
//! [`crate::storage::LocalOwnerRepository::describe_change`] and
//! [`crate::storage::LocalOwnerRepository::done_change`].
//!
//! `change bind --commit OID [--path PATH] [CHANGE]` binds one Git commit of the registered
//! Git worktree of PATH to a change, the current change by default (step 8, slice 2). It reads
//! the commit through [`crate::git_reader`], and calls
//! [`crate::storage::LocalOwnerRepository::bind_change`], which in one transaction writes the
//! version and one private point. A second bind of the same commit writes nothing when a live
//! point of the change has exactly the members that it would write.
//!
//! `change bind --head` binds the commit that `HEAD` of the worktree names (step 8, slice 3).
//! First it takes a snapshot. The snapshot adds the new working files that a native compartment
//! claims. It then commits the working files of the compartments, but not those of the code,
//! with the comment `Snapshot at Git commit OID`. The add, the commit and the bind are three
//! transactions.
//!
//! `change link CHANGE [--checkin [NAME:]HASH]... [--version OID]... [--task ID]...` writes one
//! private point of a change by hand, or nothing when a live point has the same members, and
//! `change unlink point:PREFIX` withdraws a point (step 9, slice 2). They call
//! [`crate::storage::LocalOwnerRepository::link_change`] and
//! [`crate::storage::LocalOwnerRepository::unlink_point`].
//!
//! `gos v commit --change CHANGE|task:ID` resolves its change through `commit_change`, and
//! prints the members of its point through `member_words`, as `change show` does.
//!
//! `change hooks show` prints the post-commit hook, which runs `bind --head`.
//! `change hooks install --hook post-commit` writes the hook into the common Git directory.
//! Both go through the private module `hooks`.
//!
//! `change show CHANGE` prints the key, the title, the task and the source of one change, its
//! done mark and its description, then its versions and points, or the line `points: none yet`.
//! CHANGE is a change key or a unique prefix of one, or `task:ID`, which names the one live
//! change of the task for the source of PATH. The text output is provisional.
//!
//! The exit statuses are these:
//! - 64 for a usage error;
//! - 69 for a planned subcommand or option that this build does not have, such as `done --version`;
//! - 74 for an I/O or storage failure;
//! - 78 for an unknown task or change, a task or a prefix with two or more matches, a PATH
//!   that no source holds, a Git worktree that no longer matches its registration, and a
//!   repository that no command can use.
//!
//! ## Recommendations
//! Keep the usage in step with the help table, and the printed lines in step with the
//! user guides.
use crate::change_record::CommitAlgorithm;
use crate::product::issue::IssueFailure;
use crate::storage::{
    AtRef, BoundWorkingCopy, ChangeBind, ChangeBound, ChangeEntry, ChangeFinished, ChangeLink,
    ChangeQuery, ChangeSource, ChangeStarted, LinkCheckin, PointEntry, PointMember, PointUnlink,
    PointWritten, PointsAt, SourceEntry,
};
use std::{ffi::OsString, io::Write, path::Path, path::PathBuf};

mod hooks;

/// The usage of `change`.
pub(crate) const USAGE: &str = "Usage: gossil vcs change start task:ID [--path PATH] [--repository REPO]\n       gossil vcs change new [--title TEXT] [-m TEXT|-M FILE] [--path PATH] [--repository REPO]\n       gossil vcs change describe CHANGE|task:ID [--title TEXT] [-m TEXT|-M FILE] [--path PATH] [--repository REPO]\n       gossil vcs change done CHANGE|task:ID [--path PATH] [--repository REPO]\n       gossil vcs change bind --commit OID|--head [--path PATH] [CHANGE|task:ID] [--repository REPO]\n       gossil vcs change link CHANGE|task:ID [--checkin [NAME:]HASH]... [--version OID]... [--task ID]... [--path PATH] [--repository REPO]\n       gossil vcs change unlink point:PREFIX [--repository REPO]\n       gossil vcs change show CHANGE|task:ID [--path PATH] [--repository REPO]\n       gossil vcs change show --at git:OID|checkin:HASH|task:ID|PREFIX [--repository REPO]\n       gossil vcs change hooks show [--path PATH] [--repository REPO]\n       gossil vcs change hooks install --hook post-commit [--path PATH] [--repository REPO]";

/// The prefix of an argument that names a task.
const TASK: &str = "task:";

/// The fewest hexadecimal digits of `point:PREFIX`, as `change show` prints the address.
const POINT_DIGITS: usize = 10;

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
    /// Bind a Git commit to a change.
    Bind {
        /// The repository, or `None` for the repository of the current checkout.
        repository: Option<PathBuf>,
        /// The commit of `--commit`, or `HEAD` of `--head`.
        commit: Commit,
        /// A change key or a prefix of one, `task:` and a task, or `None` for the current
        /// change of the source.
        change: Option<String>,
        /// The path of the source, or `None` for the current folder.
        path: Option<PathBuf>,
    },
    /// Print or install the post-commit hook.
    Hooks {
        /// The repository, or `None` for the repository of the current checkout.
        repository: Option<PathBuf>,
        /// The path of the Git worktree, or `None` for the current folder.
        path: Option<PathBuf>,
        /// Install the hook, rather than print it.
        install: bool,
    },
    /// Show each point that names a Git commit, a check-in or a task.
    ShowAt {
        /// The repository, or `None` for the repository of the current checkout.
        repository: Option<PathBuf>,
        /// REF.
        at: At,
    },
    /// Make a change with no task.
    New {
        /// The repository, or `None` for the repository of the current checkout.
        repository: Option<PathBuf>,
        /// The path of the source, or `None` for the current folder.
        path: Option<PathBuf>,
        /// The description, which may be empty.
        text: Description,
    },
    /// Set the description of a change.
    Describe {
        /// The repository, or `None` for the repository of the current checkout.
        repository: Option<PathBuf>,
        /// A change key or a prefix of one, or `task:` and a task.
        change: String,
        /// The path of the source, for `task:ID`, or `None` for the current folder.
        path: Option<PathBuf>,
        /// The new title and body; at least one is given.
        text: Description,
    },
    /// Mark a change done.
    Done {
        /// The repository, or `None` for the repository of the current checkout.
        repository: Option<PathBuf>,
        /// A change key or a prefix of one, or `task:` and a task.
        change: String,
        /// The path of the source, for `task:ID`, or `None` for the current folder.
        path: Option<PathBuf>,
    },
    /// Write a point by hand.
    Link {
        /// The repository, or `None` for the repository of the current checkout.
        repository: Option<PathBuf>,
        /// A change key or a prefix of one, or `task:` and a task.
        change: String,
        /// The path of the source, for `task:ID`, or `None` for the current folder.
        path: Option<PathBuf>,
        /// Each `--checkin`: the name of its compartment, if given, and the hash or a prefix,
        /// in lowercase hex.
        checkins: Vec<(Option<String>, String)>,
        /// Each `--version`: the Git commit or the check-in of a version, in full or a
        /// prefix, in lowercase hex.
        versions: Vec<String>,
        /// Each `--task`: a task ID or a prefix of one.
        tasks: Vec<String>,
    },
    /// Withdraw a point.
    Unlink {
        /// The repository, or `None` for the repository of the current checkout.
        repository: Option<PathBuf>,
        /// The prefix of the address, in lowercase hex.
        point: String,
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

/// REF of `change show --at`, with each prefix in lowercase hex.
#[derive(Debug, PartialEq)]
enum At {
    /// `git:OID`, the ID or a prefix of a Git commit.
    Git(String),
    /// `checkin:HASH`, the hash or a prefix of a check-in.
    Checkin(String),
    /// `task:ID`, a task ID or a prefix of one.
    Task(String),
    /// A bare prefix of a Git commit or of a check-in.
    Bare(String),
}

/// Read REF of `change show --at`.
/// # Arguments
/// * `text` - REF.
/// # Returns
/// REF, with each prefix in lowercase hex.
/// # Errors
/// Refuses each other form with status 64.
fn at_ref(text: &str) -> Result<At, IssueFailure> {
    let hex = |prefix: &str| {
        ((4..=64).contains(&prefix.len()) && prefix.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .then(|| prefix.to_ascii_lowercase())
    };
    let at = match text.split_once(':') {
        Some(("git", oid)) => hex(oid).map(At::Git),
        Some(("checkin", hash)) => hex(hash).map(At::Checkin),
        Some(("task", task)) => is_id(task).then(|| At::Task(task.to_owned())),
        Some(_) => None,
        None => hex(text).map(At::Bare),
    };
    at.ok_or_else(|| {
        usage(&format!(
            "change show --at takes git:OID, checkin:HASH, task:ID or a prefix of 4 to 64 hex digits, not {text}"
        ))
    })
}

/// The title and the body that `new` and `describe` give.
#[derive(Debug, Default, PartialEq)]
struct Description {
    /// The title of `--title`.
    title: Option<String>,
    /// The body of `-m`, or of `-M FILE`, `-` for the standard input.
    body: Option<Body>,
}

/// Where the body of a description comes from.
#[derive(Debug, PartialEq)]
enum Body {
    /// The text of `-m`.
    Text(String),
    /// The file of `-M`, or `-` for the standard input.
    File(PathBuf),
}

/// The commit that `bind` binds.
#[derive(Debug, PartialEq)]
enum Commit {
    /// The commit of `--commit`: its full ID, in lowercase hex.
    Id(String),
    /// The commit that `HEAD` of the worktree names, for `--head`, after the snapshot of the
    /// working files of the compartments.
    Head,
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

/// Split an option of the form `--NAME=VALUE`.
/// # Arguments
/// * `text` - An argument.
/// # Returns
/// The option and its value, or the argument and `None` when it has no such form.
fn split_flag(text: &str) -> (&str, Option<&str>) {
    match text.split_once('=') {
        Some((flag, value)) if flag.starts_with("--") => (flag, Some(value)),
        _ => (text, None),
    }
}

/// Take the value of an option, from its `=VALUE` or from the next argument.
/// # Arguments
/// * `flag` - The option.
/// * `inline` - The value after `=`, if any.
/// * `args` - The arguments that follow.
/// # Returns
/// The value.
/// # Errors
/// Refuses a missing or empty value with status 64.
fn option_value(
    flag: &str,
    inline: Option<&str>,
    args: &mut std::slice::Iter<'_, OsString>,
) -> Result<OsString, IssueFailure> {
    let value = match inline {
        Some(value) => Some(OsString::from(value)),
        None => args.next().cloned(),
    };
    value
        .filter(|value| !value.is_empty())
        .ok_or_else(|| usage(&format!("{flag} needs a value")))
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
        Some(verb @ ("start" | "show" | "bind" | "new" | "describe" | "done")) => verb,
        Some("hooks") => return hooks_request(args.as_slice()),
        Some("link") => return link_request(args.as_slice()),
        Some("unlink") => return unlink_request(args.as_slice()),
        Some("--help" | "-h") => return Ok(Request::Help),
        _ => {
            return Err(usage(
                "change needs the subcommand start, new, describe, done, bind, link, unlink, show or hooks",
            ));
        }
    };
    let (mut repository, mut path, mut name, mut commit) = (None, None, None, None);
    let mut at = None;
    let mut head = false;
    let mut text = Description::default();
    let describes = matches!(verb, "new" | "describe");
    while let Some(arg) = args.next() {
        let given = arg
            .to_str()
            .ok_or_else(|| usage("change arguments must be UTF-8"))?;
        if matches!(given, "--help" | "-h") {
            return Ok(Request::Help);
        }
        let (flag, inline) = split_flag(given);
        // The options of a later slice (COMP-13).
        let later = match verb {
            "new" => ["--issue", "--source-repository", "--base", "--parent"].contains(&flag),
            "done" => flag == "--version",
            _ => false,
        };
        if later {
            return Err(IssueFailure::new(
                69,
                format!("gossil: change {verb} {flag} is not available in this build"),
            ));
        }
        if describes
            && matches!(
                flag,
                "--title" | "-m" | "--message" | "-M" | "--message-file"
            )
        {
            // A title or a body may be empty, so these values may be empty too.
            let value = match inline {
                Some(value) => value.to_owned(),
                None => args
                    .next()
                    .ok_or_else(|| usage(&format!("{flag} needs a value")))?
                    .to_str()
                    .ok_or_else(|| usage("change arguments must be UTF-8"))?
                    .to_owned(),
            };
            let twice = if flag == "--title" {
                text.title.replace(value).is_some()
            } else {
                let body = if matches!(flag, "-m" | "--message") {
                    Body::Text(value)
                } else if value.is_empty() {
                    return Err(usage(&format!("{flag} needs a value")));
                } else {
                    Body::File(PathBuf::from(value))
                };
                text.body.replace(body).is_some()
            };
            if twice {
                return Err(usage(&format!(
                    "{} is given twice",
                    if flag == "--title" {
                        "--title"
                    } else {
                        "the body (-m or -M)"
                    }
                )));
            }
            continue;
        }
        let text = given;
        let slot = match flag {
            "--repository" => &mut repository,
            "--path" => &mut path,
            "--commit" if verb == "bind" => &mut commit,
            "--at" if verb == "show" => &mut at,
            "--head" if verb == "bind" && inline.is_none() => {
                if head {
                    return Err(usage("--head is given twice"));
                }
                head = true;
                continue;
            }
            _ if !text.starts_with('-') && name.is_none() && verb != "new" => {
                name = Some(text.to_owned());
                continue;
            }
            _ => return Err(usage(&format!("unknown change argument {text}"))),
        };
        if slot.is_some() {
            return Err(usage(&format!("{flag} is given twice")));
        }
        *slot = Some(PathBuf::from(option_value(flag, inline, &mut args)?));
    }
    if verb == "bind" {
        return bind_request(repository, (commit, head), name, path);
    }
    if verb == "new" {
        return Ok(Request::New {
            repository,
            path,
            text,
        });
    }
    if let Some(at) = at {
        if name.is_some() || path.is_some() {
            return Err(usage("change show --at REF takes no CHANGE and no --path"));
        }
        return Ok(Request::ShowAt {
            repository,
            at: at_ref(&at.to_string_lossy())?,
        });
    }
    let name = name.ok_or_else(|| {
        usage(&format!(
            "change {verb} needs {}",
            if verb == "start" { "task:ID" } else { "CHANGE" }
        ))
    })?;
    match (verb, name.strip_prefix(TASK)) {
        ("start" | "show" | "describe" | "done", Some(task)) if is_id(task) => {}
        ("start", _) => {
            return Err(usage(&format!(
                "change start takes task:ID, where ID is a task ID or a prefix of one, not {name}"
            )));
        }
        (_, None) if is_id(&name) => {}
        _ => {
            return Err(usage(&format!(
                "change {verb} takes a change key, a prefix of one, or task:ID, not {name}"
            )));
        }
    }
    Ok(match verb {
        "start" => Request::Start {
            repository,
            task: name[TASK.len()..].to_owned(),
            path,
        },
        "describe" => {
            if text.title.is_none() && text.body.is_none() {
                return Err(usage(
                    "change describe needs --title TEXT, -m TEXT or -M FILE",
                ));
            }
            Request::Describe {
                repository,
                change: name,
                path,
                text,
            }
        }
        "done" => Request::Done {
            repository,
            change: name,
            path,
        },
        _ => Request::Show {
            repository,
            change: name,
            path,
        },
    })
}

/// Check the arguments of `change bind`.
/// # Arguments
/// * `repository` - The value of `--repository`.
/// * `commit` - The value of `--commit`, and whether `--head` is given.
/// * `change` - The positional CHANGE, if given.
/// * `path` - The value of `--path`.
/// # Returns
/// The request, with the commit ID in lowercase.
/// # Errors
/// Refuses neither or both of `--commit` and `--head`, a commit that is not a full ID in
/// hex, and a CHANGE that is not a change key, a prefix of one or `task:ID`, with status 64.
fn bind_request(
    repository: Option<PathBuf>,
    commit: (Option<PathBuf>, bool),
    change: Option<String>,
    path: Option<PathBuf>,
) -> Result<Request, IssueFailure> {
    let commit = match commit {
        (Some(_), true) => return Err(usage("change bind takes --commit OID or --head, not both")),
        (None, false) => return Err(usage("change bind needs --commit OID or --head")),
        (None, true) => Commit::Head,
        (Some(commit), false) => {
            let commit = commit.to_string_lossy().to_ascii_lowercase();
            if !matches!(commit.len(), 40 | 64)
                || !commit.bytes().all(|byte| byte.is_ascii_hexdigit())
            {
                return Err(usage(&format!(
                    "change bind --commit takes the full ID of a Git commit, 40 or 64 hex digits, not {commit}; git rev-parse REV gives it"
                )));
            }
            Commit::Id(commit)
        }
    };
    if let Some(name) = &change {
        let task = name.strip_prefix(TASK);
        if !task.map_or_else(|| is_id(name), is_id) {
            return Err(usage(&format!(
                "change bind takes a change key, a prefix of one, or task:ID, not {name}"
            )));
        }
    }
    Ok(Request::Bind {
        repository,
        commit,
        change,
        path,
    })
}

/// Check a hash or a prefix of one: 4 to 64 hexadecimal digits in either letter case.
/// # Arguments
/// * `text` - The text.
/// # Returns
/// The prefix in lowercase, or `None` for any other text.
fn hex_prefix(text: &str) -> Option<String> {
    ((4..=64).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| text.to_ascii_lowercase())
}

/// Parse the arguments of `change link`.
/// # Arguments
/// * `args` - The arguments after `link`.
/// # Returns
/// The request.
/// # Errors
/// Refuses a missing or bad CHANGE, an unknown or repeated option, a missing value, a
/// check-in or a version that is not 4 to 64 hex digits, a task that is not a Gest ID or a
/// prefix of one, and a request with no member, with status 64.
fn link_request(args: &[OsString]) -> Result<Request, IssueFailure> {
    let mut args = args.iter();
    let (mut repository, mut path, mut change) = (None, None, None);
    let (mut checkins, mut versions, mut tasks) = (Vec::new(), Vec::new(), Vec::new());
    while let Some(arg) = args.next() {
        let given = arg
            .to_str()
            .ok_or_else(|| usage("change arguments must be UTF-8"))?;
        if matches!(given, "--help" | "-h") {
            return Ok(Request::Help);
        }
        let (flag, inline) = split_flag(given);
        let value = |args: &mut std::slice::Iter<'_, OsString>| {
            option_value(flag, inline, args).map(|value| value.to_string_lossy().into_owned())
        };
        match flag {
            "--repository" | "--path" => {
                let slot = if flag == "--path" {
                    &mut path
                } else {
                    &mut repository
                };
                if slot.is_some() {
                    return Err(usage(&format!("{flag} is given twice")));
                }
                *slot = Some(PathBuf::from(value(&mut args)?));
            }
            "--checkin" => {
                let text = value(&mut args)?;
                let (name, hash) = match text.rsplit_once(':') {
                    Some((name, hash)) if !name.is_empty() => (Some(name.to_owned()), hash),
                    Some(_) => (None, ""),
                    None => (None, text.as_str()),
                };
                let hash = hex_prefix(hash).ok_or_else(|| {
                    usage(&format!(
                        "change link --checkin takes HASH or NAME:HASH, where HASH is 4 to 64 hex digits of a check-in, not {text}"
                    ))
                })?;
                checkins.push((name, hash));
            }
            "--version" => {
                let text = value(&mut args)?;
                versions.push(hex_prefix(&text).ok_or_else(|| {
                    usage(&format!(
                        "change link --version takes 4 to 64 hex digits of the Git commit or check-in of a version, not {text}"
                    ))
                })?);
            }
            "--task" => {
                let text = value(&mut args)?;
                if !is_id(&text) {
                    return Err(usage(&format!(
                        "change link --task takes a task ID or a prefix of one, not {text}"
                    )));
                }
                tasks.push(text);
            }
            _ if !given.starts_with('-') && change.is_none() => {
                change = Some(given.to_owned());
            }
            _ => return Err(usage(&format!("unknown change link argument {given}"))),
        }
    }
    let change = change.ok_or_else(|| usage("change link needs CHANGE"))?;
    if !change
        .strip_prefix(TASK)
        .map_or_else(|| is_id(&change), is_id)
    {
        return Err(usage(&format!(
            "change link takes a change key, a prefix of one, or task:ID, not {change}"
        )));
    }
    if checkins.is_empty() && versions.is_empty() && tasks.is_empty() {
        return Err(usage(
            "change link needs at least one member: --checkin [NAME:]HASH, --version OID or --task ID",
        ));
    }
    Ok(Request::Link {
        repository,
        change,
        path,
        checkins,
        versions,
        tasks,
    })
}

/// Parse the arguments of `change unlink`.
/// # Arguments
/// * `args` - The arguments after `unlink`.
/// # Returns
/// The request.
/// # Errors
/// Refuses a missing or bad `point:PREFIX`, and an unknown or repeated option, with status
/// 64.
fn unlink_request(args: &[OsString]) -> Result<Request, IssueFailure> {
    let mut args = args.iter();
    let (mut repository, mut point) = (None, None);
    while let Some(arg) = args.next() {
        let given = arg
            .to_str()
            .ok_or_else(|| usage("change arguments must be UTF-8"))?;
        if matches!(given, "--help" | "-h") {
            return Ok(Request::Help);
        }
        let (flag, inline) = split_flag(given);
        if flag == "--repository" {
            if repository.is_some() {
                return Err(usage("--repository is given twice"));
            }
            repository = Some(PathBuf::from(option_value(flag, inline, &mut args)?));
            continue;
        }
        if given.starts_with('-') || point.is_some() {
            return Err(usage(&format!("unknown change unlink argument {given}")));
        }
        let prefix = given
            .strip_prefix("point:")
            .filter(|prefix| {
                (POINT_DIGITS..=64).contains(&prefix.len())
                    && prefix.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
            .ok_or_else(|| {
                usage(&format!(
                    "change unlink takes point:PREFIX, where PREFIX is {POINT_DIGITS} to 64 hex digits of the address that gos v change show prints, not {given}"
                ))
            })?;
        point = Some(prefix.to_ascii_lowercase());
    }
    let point = point.ok_or_else(|| usage("change unlink needs point:PREFIX"))?;
    Ok(Request::Unlink { repository, point })
}

/// Parse the arguments of `change hooks`.
/// # Arguments
/// * `args` - The arguments after `hooks`.
/// # Returns
/// The request.
/// # Errors
/// Refuses a missing or unknown subcommand, an unknown or repeated option, a missing value,
/// an install without `--hook`, and a hook other than `post-commit`, with status 64. A hook
/// of a later slice, `post-rewrite`, exits 69.
fn hooks_request(args: &[OsString]) -> Result<Request, IssueFailure> {
    let mut args = args.iter();
    let install = match args.next().and_then(|arg| arg.to_str()) {
        Some("show") => false,
        Some("install") => true,
        Some("--help" | "-h") => return Ok(Request::Help),
        _ => return Err(usage("change hooks needs the subcommand show or install")),
    };
    let (mut repository, mut path, mut hook) = (None, None, None);
    while let Some(arg) = args.next() {
        let text = arg
            .to_str()
            .ok_or_else(|| usage("change arguments must be UTF-8"))?;
        if matches!(text, "--help" | "-h") {
            return Ok(Request::Help);
        }
        let (flag, inline) = split_flag(text);
        let slot = match flag {
            "--repository" => &mut repository,
            "--path" => &mut path,
            "--hook" if install => &mut hook,
            _ => return Err(usage(&format!("unknown change hooks argument {text}"))),
        };
        if slot.is_some() {
            return Err(usage(&format!("{flag} is given twice")));
        }
        *slot = Some(PathBuf::from(option_value(flag, inline, &mut args)?));
    }
    if install {
        match hook.as_deref().and_then(Path::to_str) {
            Some(hooks::HOOK) => {}
            Some("post-rewrite") => {
                return Err(IssueFailure::new(
                    69,
                    "gossil: the post-rewrite hook is not available in this build",
                ));
            }
            Some(other) => {
                return Err(usage(&format!(
                    "change hooks install takes --hook post-commit, not {other}"
                )));
            }
            None => return Err(usage("change hooks install needs --hook post-commit")),
        }
    }
    Ok(Request::Hooks {
        repository,
        path,
        install,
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
    /// The root of the Git worktree of a Git source, or `None` for the native history.
    root: Option<PathBuf>,
    /// PATH, made canonical.
    path: PathBuf,
}

/// Check that a registered Git location is still the worktree that `source add` or
/// `source locate` read.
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
            "the Git worktree {} of the registry entry {} ({}) {why}, so nothing was written; when the worktree moved, gos v source locate {} --path NEW_ROOT --replace {} writes its new root into the location",
            root.display(),
            entry.registry_id,
            entry.label,
            entry.registry_id,
            location.location_id
        ))
    };
    let meta = std::fs::metadata(root).map_err(|_| stale("cannot be read"))?;
    // The open comes first, so that a shallow clone at the root is refused by that name
    // (GIT-T08).
    let git = crate::git_reader::GitRepository::open(root, crate::git_reader::Limits::STANDARD)
        .map_err(|error| {
            stale(&format!(
                "is no Git worktree that this build reads: {error}"
            ))
        })?;
    if meta.dev().to_string() != location.device || meta.ino().to_string() != location.inode {
        return Err(stale(
            "is another folder than the one that the location names",
        ));
    }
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

/// Name the registry entry whose Git repository a folder is, when the folder is a Git
/// worktree that holds an anchor commit of an entry, and the command that makes it a
/// location of that entry.
/// # Arguments
/// * `entries` - The registry entries.
/// * `folder` - The folder.
/// # Returns
/// The words that start with `; `, or the empty text.
fn unlocated(entries: &[SourceEntry], folder: &Path) -> String {
    let Ok(git) =
        crate::git_reader::GitRepository::open(folder, crate::git_reader::Limits::STANDARD)
    else {
        return String::new();
    };
    entries
        .iter()
        .filter(|entry| entry.backend == "git")
        .find(|entry| crate::vcs_source::holds_anchor(&git, entry))
        .map_or_else(String::new, |entry| {
            format!(
                "; it is a worktree of the registry entry {} ({}), and gos v source locate {} --path {} adds it as a location, or with --replace LOCATION_ID writes it into a location that moved",
                entry.registry_id,
                entry.label,
                entry.registry_id,
                git.worktree().display()
            )
        })
}

/// Find a Git worktree of an entry between PATH and a root, the root left out.
///
/// Such a worktree is no location, so the source of the root does not hold PATH.
/// # Arguments
/// * `entries` - The registry entries.
/// * `path` - The canonical PATH.
/// * `top` - The root of the location or of the working copy.
/// # Returns
/// The refusal that names the worktree and its entry, if one is found.
fn nested_worktree(entries: &[SourceEntry], path: &Path, top: &Path) -> Option<IssueFailure> {
    let mut folder = Some(path);
    while let Some(here) = folder
        && here != top
        && here.starts_with(top)
    {
        if std::fs::symlink_metadata(here.join(".git")).is_ok() {
            let hint = unlocated(entries, here);
            if !hint.is_empty() {
                return Some(refused(format!(
                    "{} is in the Git worktree at {}, which is no location{hint}",
                    path.display(),
                    here.display()
                )));
            }
        }
        folder = here.parent();
    }
    None
}

/// Find the source of PATH.
///
/// A registered Git worktree whose root holds PATH is the source, the deepest one when
/// several do. Otherwise the working copy of the command is the source when its root holds
/// PATH and no `.git` is at that root. A Git worktree of an entry between PATH and that root
/// is no location, so it is refused.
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
        if let Some(refusal) = nested_worktree(entries, &path, &root) {
            return Err(refusal);
        }
        check_location(entry, &root, location)?;
        return Ok(Found {
            source: ChangeSource::Git {
                registry_id: entry.registry_id.clone(),
                location_id: location.location_id.clone(),
            },
            words: format!("git {} ({})", entry.label, entry.registry_id),
            root: Some(root),
            path,
        });
    }
    if !path.starts_with(working) {
        return Err(refused(format!(
            "no source holds {}: it is in no registered Git worktree and not in the working copy at {}{}",
            path.display(),
            working.display(),
            unlocated(entries, &path)
        )));
    }
    if std::fs::symlink_metadata(working.join(".git")).is_ok() {
        let hint = unlocated(entries, working);
        return Err(refused(if hint.is_empty() {
            format!(
                "the working copy at {} holds .git, so its source is that Git repository; register it with gos v source add --backend git --path {} --label NAME",
                working.display(),
                working.display()
            )
        } else {
            format!(
                "the working copy at {} holds .git, so its source is that Git repository, which is no location{hint}",
                working.display()
            )
        }));
    }
    if let Some(refusal) = nested_worktree(entries, &path, working) {
        return Err(refusal);
    }
    Ok(Found {
        source: ChangeSource::Native {
            checkout_id: checkout.to_owned(),
        },
        words: "native".to_owned(),
        root: None,
        path,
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

/// Find the change of `gos v commit --change CHANGE|task:ID`.
///
/// CHANGE is a change key or a prefix of one, and `task:ID` the live change of a task in
/// the native history, as `change show` resolves them. The change must have the native
/// history of this repository as its source, since a commit records that history. Every
/// refusal comes before the commit writes.
/// # Arguments
/// * `owner` - The open repository.
/// * `view` - The working copy of the commit.
/// * `name` - CHANGE as given.
/// # Returns
/// The key of the change, and whether `task:ID` named it.
/// # Errors
/// Refuses no change, two or more changes and a change of a Git source, and gives the
/// refusals of the reads, whose errors keep their chain for the retry of a locked SQLite
/// file.
pub(crate) async fn commit_change(
    owner: &mut crate::storage::LocalOwnerRepository,
    view: &crate::storage::CheckoutView,
    name: &str,
) -> Result<(String, bool), Box<dyn std::error::Error>> {
    let limits = crate::vcs_open::limits();
    let (found, task) = match name.strip_prefix(TASK) {
        None => (
            owner.find_changes(ChangeQuery::Key(name), limits).await?,
            None,
        ),
        Some(prefix) => {
            let task = match owner.find_task(prefix, limits).await? {
                crate::storage::IssueMatch::One(id) => id,
                crate::storage::IssueMatch::None => {
                    return Err(format!(
                        "commit --change: no task has the ID {prefix}; nothing was recorded"
                    )
                    .into());
                }
                crate::storage::IssueMatch::Many(count) => {
                    return Err(format!(
                        "commit --change: {count} tasks have an ID that starts with {prefix}; give more of the ID. Nothing was recorded"
                    )
                    .into());
                }
            };
            let source = ChangeSource::Native {
                checkout_id: view.checkout_id.clone(),
            };
            let changes = owner
                .find_changes(
                    ChangeQuery::Task {
                        task: &task,
                        source: &source,
                    },
                    limits,
                )
                .await?;
            (changes, Some(task))
        }
    };
    let entry = match (found.as_slice(), task) {
        ([one], _) => one.clone(),
        ([], Some(task)) => {
            return Err(format!(
                "commit --change: the task {task} has no live change in the native history; gos v change start task:{task} starts one. Nothing was recorded"
            )
            .into());
        }
        ([], None) => {
            return Err(format!(
                "commit --change: no change has a key that starts with {name}; nothing was recorded"
            )
            .into());
        }
        (many, _) => {
            let keys: Vec<&str> = many.iter().map(|entry| entry.key.as_str()).collect();
            return Err(format!(
                "commit --change: {name} names {} changes; give one change key: {}. Nothing was recorded",
                keys.len(),
                keys.join(", ")
            )
            .into());
        }
    };
    if entry.backend != "native" {
        return Err(format!(
            "commit --change: the change {} has the source {}, and a commit records the native history of this repository; gos v change bind binds its Git commits. Nothing was recorded",
            entry.key,
            source_words(&entry)
        )
        .into());
    }
    Ok((entry.key, name.starts_with(TASK)))
}

/// Give the words of one member of a point, as `change show` prints them.
/// # Arguments
/// * `member` - The member.
/// # Returns
/// Such as `version native HASH`, `checkin main HASH` or `task ID`.
pub(crate) fn member_words(member: &PointMember) -> String {
    match member {
        PointMember::Version { backend, oid } => format!("version {backend} {oid}"),
        PointMember::Checkin {
            compartment,
            checkin,
        } => format!("checkin {compartment} {checkin}"),
        PointMember::State { task } => format!("task {task}"),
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

/// Read the body of a description.
/// # Arguments
/// * `body` - The text of `-m`, or the file of `-M`, `-` for the standard input.
/// * `limit` - The most bytes that the body may have.
/// # Returns
/// The body.
/// # Errors
/// Refuses a file that cannot be read with status 74, and a body over the limit or not
/// UTF-8 with status 64.
fn read_body(body: &Body, limit: usize) -> Result<String, IssueFailure> {
    use std::io::Read;
    let bytes = match body {
        Body::Text(text) => text.clone().into_bytes(),
        Body::File(file) => {
            let reader: Box<dyn Read> = if file.as_os_str() == "-" {
                Box::new(std::io::stdin().lock())
            } else {
                Box::new(std::fs::File::open(file).map_err(|error| {
                    IssueFailure::new(
                        74,
                        format!("gossil: -M {} cannot be read: {error}", file.display()),
                    )
                })?)
            };
            let mut bytes = Vec::new();
            reader
                .take(u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1))
                .read_to_end(&mut bytes)
                .map_err(|error| {
                    IssueFailure::new(
                        74,
                        format!("gossil: -M {} cannot be read: {error}", file.display()),
                    )
                })?;
            bytes
        }
    };
    if bytes.len() > limit {
        return Err(usage(&format!(
            "the description is over {limit} bytes, the most that one ticket change holds"
        )));
    }
    String::from_utf8(bytes).map_err(|_| usage("the description is not UTF-8"))
}

/// The title and the body of a description, after the body is read.
struct Text {
    /// The title, or `None` to keep it.
    title: Option<String>,
    /// The body, or `None` to keep it.
    body: Option<String>,
}

/// Read the body of a description, once, before the first attempt of the command.
/// # Arguments
/// * `text` - The description as given.
/// # Returns
/// The title and the body.
/// # Errors
/// Gives the refusals of [`read_body`].
fn read_text(text: Description) -> Result<Text, IssueFailure> {
    let limit = crate::product::issue::limits().admission.parser.input_bytes;
    let body = text
        .body
        .as_ref()
        .map(|body| read_body(body, limit))
        .transpose()?;
    Ok(Text {
        title: text.title,
        body,
    })
}

/// Find the one change that CHANGE names.
/// # Arguments
/// * `owner` - The open repository.
/// * `view` - The working copy of the current folder.
/// * `change` - A change key or a prefix of one, or `task:ID`.
/// * `path` - The path of the source, for `task:ID`.
/// # Returns
/// The change.
/// # Errors
/// Gives the refusals of [`full_task`], [`find_source`], the read and [`one_change`].
async fn resolve_change(
    owner: &mut crate::storage::LocalOwnerRepository,
    view: &crate::storage::CheckoutView,
    change: &str,
    path: Option<&Path>,
) -> Result<ChangeEntry, IssueFailure> {
    let (found, task) = find_named(owner, view, change, path).await?;
    one_change(&found, task, change)
}

/// Read the changes that CHANGE names.
/// # Arguments
/// * `owner` - The open repository.
/// * `view` - The working copy of the current folder.
/// * `change` - A change key or a prefix of one, or `task:ID`.
/// * `path` - The path of the source, for `task:ID`.
/// # Returns
/// The changes, and the full Gest ID of the task for `task:ID`.
/// # Errors
/// Gives the refusals of [`full_task`], [`find_source`] and the read.
async fn find_named(
    owner: &mut crate::storage::LocalOwnerRepository,
    view: &crate::storage::CheckoutView,
    change: &str,
    path: Option<&Path>,
) -> Result<(Vec<ChangeEntry>, Option<String>), IssueFailure> {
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
            let task = full_task(owner, task).await?;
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

/// Make a change with no task in one transaction, and make it the current change.
/// # Arguments
/// * `repository` - The repository.
/// * `checkout` - The checkout of the current folder.
/// * `path` - The path of the source.
/// * `text` - The title and the body.
/// # Returns
/// The key of the change and the words of its source.
/// # Errors
/// Gives the refusals of [`find_source`] and the write.
async fn new_change(
    repository: PathBuf,
    checkout: String,
    path: Option<&Path>,
    text: &Text,
) -> Result<(String, String), IssueFailure> {
    let (mut owner, view) = crate::vcs_open::admit_existing(repository, checkout)
        .await
        .map_err(boxed_failure)?;
    let limits = crate::product::issue::limits();
    let entries = owner
        .source_entries(limits.admission)
        .await
        .map_err(failure_of)?;
    let found = find_source(&entries, &view.checkout_id, &view.registered_root, path)?;
    // A change belongs to the project of the repository, as a task does.
    if owner
        .bound_project(&view.checkout_id, limits)
        .await
        .map_err(failure_of)?
        .is_none()
    {
        return Err(refused(
            "this working copy has no project, so a change has none to belong to; gos i init makes one",
        ));
    }
    let login = crate::product::issue::login()?;
    let now = crate::product::issue::creation("change new")?;
    let key = crate::gest_model::primitives::Id::new().to_string();
    owner
        .new_change(
            crate::storage::ChangeNew {
                source: &found.source,
                key: &key,
                ticket: &now.ticket_id,
                title: text.title.as_deref().unwrap_or_default(),
                body: text.body.as_deref().unwrap_or_default(),
                date: now.date,
                stamp: &now.stamp,
                user: &login,
            },
            limits,
        )
        .await
        .map_err(failure_of)?;
    Ok((key, found.words))
}

/// Set the description of a change in one transaction.
/// # Arguments
/// * `repository` - The repository.
/// * `checkout` - The checkout of the current folder.
/// * `change` - A change key or a prefix of one, or `task:ID`.
/// * `path` - The path of the source, for `task:ID`.
/// * `text` - The new title and body.
/// # Returns
/// The key of the change, and whether the command wrote.
/// # Errors
/// Gives the refusals of [`resolve_change`] and the write.
async fn describe(
    repository: PathBuf,
    checkout: String,
    change: &str,
    path: Option<&Path>,
    text: &Text,
) -> Result<(String, bool), IssueFailure> {
    let (mut owner, view) = crate::vcs_open::admit_existing(repository, checkout)
        .await
        .map_err(boxed_failure)?;
    let entry = resolve_change(&mut owner, &view, change, path).await?;
    let login = crate::product::issue::login()?;
    let now = crate::product::issue::creation("change describe")?;
    let written = owner
        .describe_change(
            crate::storage::ChangeDescribe {
                change: &entry.key,
                title: text.title.as_deref(),
                body: text.body.as_deref(),
                date: now.date,
                user: &login,
            },
            crate::product::issue::limits(),
        )
        .await
        .map_err(failure_of)?;
    Ok((entry.key, written))
}

/// Mark a change done in one transaction.
/// # Arguments
/// * `repository` - The repository.
/// * `checkout` - The checkout of the current folder.
/// * `change` - A change key or a prefix of one, or `task:ID`.
/// * `path` - The path of the source, for `task:ID`.
/// # Returns
/// The key of the change and what the write did.
/// # Errors
/// Gives the refusals of [`resolve_change`] and the write.
async fn done(
    repository: PathBuf,
    checkout: String,
    change: &str,
    path: Option<&Path>,
) -> Result<(String, ChangeFinished), IssueFailure> {
    let (mut owner, view) = crate::vcs_open::admit_existing(repository, checkout)
        .await
        .map_err(boxed_failure)?;
    let entry = resolve_change(&mut owner, &view, change, path).await?;
    let login = crate::product::issue::login()?;
    let now = crate::product::issue::creation("change done")?;
    let finished = owner
        .done_change(
            crate::storage::ChangeFinish {
                change: &entry.key,
                date: now.date,
                user: &login,
            },
            crate::product::issue::limits(),
        )
        .await
        .map_err(failure_of)?;
    Ok((entry.key, finished))
}

/// Give the text of `change done`.
/// # Arguments
/// * `key` - The key of the change.
/// * `finished` - What the write did.
/// # Returns
/// The text to print.
fn done_text(key: &str, finished: &ChangeFinished) -> String {
    let ChangeFinished::Written {
        versions,
        tasks,
        cleared,
    } = finished
    else {
        return format!(
            "the change {key} is done already, and a done mark is final; nothing to write\n"
        );
    };
    let count = match versions {
        0 => "no version".to_owned(),
        1 => "1 version".to_owned(),
        many => format!("{many} versions"),
    };
    let mut text = format!("marked the change {key} done, with {count}, private\n");
    for task in tasks {
        text.push_str(&format!("implements: task {task}\n"));
    }
    if *versions == 0 {
        text.push_str("no implements link, because the change has no version\n");
    }
    if *cleared > 0 {
        text.push_str(&format!(
            "current change: none where it was the change {key}, so gos v change start or new names the next one\n"
        ));
    }
    text.push_str("a done mark closes no task\n");
    text
}

/// Write a point by hand in one transaction.
/// # Arguments
/// * `repository` - The repository.
/// * `checkout` - The checkout of the current folder.
/// * `request` - The parsed request: the change, the path and the members.
/// # Returns
/// What the write did.
/// # Errors
/// Gives the refusals of [`resolve_change`], [`full_task`] and the write.
async fn link(
    repository: PathBuf,
    checkout: String,
    request: &LinkArgs<'_>,
) -> Result<PointWritten, IssueFailure> {
    let (mut owner, view) = crate::vcs_open::admit_existing(repository, checkout)
        .await
        .map_err(boxed_failure)?;
    let entry = resolve_change(&mut owner, &view, request.change, request.path).await?;
    let mut tasks = Vec::new();
    for task in request.tasks {
        tasks.push(full_task(&mut owner, task).await?);
    }
    let checkins: Vec<LinkCheckin<'_>> = request
        .checkins
        .iter()
        .map(|(name, prefix)| LinkCheckin {
            compartment: name.as_deref(),
            prefix,
        })
        .collect();
    let login = crate::product::issue::login()?;
    let now = crate::product::issue::creation("change link")?;
    let relation = crate::gest_model::primitives::Id::new().to_string();
    owner
        .link_change(
            ChangeLink {
                change: &entry.key,
                checkins: &checkins,
                versions: request.versions,
                tasks: &tasks,
                relation: &relation,
                date: now.date,
                user: &login,
            },
            crate::product::issue::limits(),
        )
        .await
        .map_err(failure_of)
}

/// The members of `change link`, as the parser gives them.
struct LinkArgs<'a> {
    /// A change key or a prefix of one, or `task:ID`.
    change: &'a str,
    /// The path of the source, for `task:ID`.
    path: Option<&'a Path>,
    /// Each check-in: the name of its compartment, if given, and its hash or a prefix.
    checkins: &'a [(Option<String>, String)],
    /// Each version, by its Git commit or its check-in, in full or a prefix.
    versions: &'a [String],
    /// Each task, by its ID or a prefix.
    tasks: &'a [String],
}

/// Withdraw a point in one transaction.
/// # Arguments
/// * `repository` - The repository.
/// * `checkout` - The checkout of the current folder.
/// * `point` - The prefix of the address.
/// # Returns
/// What the write did.
/// # Errors
/// Gives the refusals of the open and the write.
async fn unlink(
    repository: PathBuf,
    checkout: String,
    point: &str,
) -> Result<PointWritten, IssueFailure> {
    let (mut owner, _) = crate::vcs_open::admit_existing(repository, checkout)
        .await
        .map_err(boxed_failure)?;
    let login = crate::product::issue::login()?;
    let now = crate::product::issue::creation("change unlink")?;
    owner
        .unlink_point(
            PointUnlink {
                prefix: point,
                date: now.date,
                user: &login,
            },
            crate::product::issue::limits(),
        )
        .await
        .map_err(failure_of)
}

/// Give the text of `change link`.
/// # Arguments
/// * `done` - What the write did.
/// # Returns
/// The first line, then the point with its members.
fn linked_text(done: &PointWritten) -> String {
    let first = if done.written {
        format!("linked a point to the change {}, private\n", done.change)
    } else {
        format!(
            "the change {} has a live point with these members; nothing to write\n",
            done.change
        )
    };
    format!("{first}{}", point_text(&done.point, ""))
}

/// Give the text of `change unlink`.
/// # Arguments
/// * `done` - What the write did.
/// # Returns
/// One line.
fn unlinked_text(done: &PointWritten) -> String {
    if done.written {
        format!(
            "withdrew {} of the change {}, private; the history keeps it\n",
            done.point.address, done.change
        )
    } else {
        format!(
            "{} of the change {} is withdrawn already; nothing to write\n",
            done.point.address, done.change
        )
    }
}

/// What `change bind` did, with the words of its output.
struct Bound {
    /// What the write did, with the point.
    bound: ChangeBound,
    /// The full ID of the commit.
    commit: String,
    /// The warnings to print on stderr: no working copy of the repository holds PATH, or
    /// the writes of the working files that the snapshot took in stopped.
    warnings: Vec<String>,
    /// The lines of the snapshot of `--head`, which come before the point.
    snapshot: Vec<String>,
}

/// Refuse a PATH whose nearest `.git` entry is not the one of the registered worktree.
///
/// A linked worktree made with `git worktree add` inside the registered one has its own
/// `HEAD`, and the hook of that commit passes its root as PATH. The deepest registered root
/// still holds PATH, so `bind --head` would bind the `HEAD` of the wrong worktree.
/// # Arguments
/// * `path` - The canonical PATH.
/// * `root` - The canonical root of the registered worktree, which holds PATH.
/// # Returns
/// Success when the nearest folder at or above PATH that holds an entry `.git` is the root.
/// # Errors
/// Refuses with status 78 another such folder, which is a Git worktree that is not
/// registered, with a message to bind its commit with `--commit`.
fn nearest_worktree(path: &Path, root: &Path) -> Result<(), IssueFailure> {
    let nearest = path
        .ancestors()
        .take_while(|folder| folder.starts_with(root))
        .find(|folder| folder.join(".git").symlink_metadata().is_ok());
    match nearest {
        Some(folder) if folder != root => Err(refused(format!(
            "{} is the root of another Git worktree inside the registered worktree {}, and bind --head reads only the HEAD of a registered worktree; bind its commit with gos v change bind --commit OID",
            folder.display(),
            root.display()
        ))),
        _ => Ok(()),
    }
}

/// Read the commit that `HEAD` of a Git worktree names.
/// # Arguments
/// * `root` - The root of the worktree.
/// # Returns
/// The full ID of the commit, in lowercase hex. A detached `HEAD` names its commit.
/// # Errors
/// Refuses with status 78 a `HEAD` that names a branch with no commit yet, and with status
/// 74 each failure to read.
fn head_commit(root: &Path) -> Result<String, IssueFailure> {
    use crate::git_reader::{GitRepository, Head, Limits};
    let git = GitRepository::open(root, Limits::STANDARD).map_err(read_failure)?;
    match git.head().map_err(read_failure)? {
        Head::Branch { tip: Some(id), .. } | Head::Detached(id) => Ok(id.to_hex()),
        Head::Branch { name, tip: None } => Err(refused(format!(
            "HEAD of the Git worktree at {} names the branch {} with no commit yet, so bind --head has no commit to bind",
            root.display(),
            String::from_utf8_lossy(&name)
        ))),
    }
}

/// Record the snapshot of `bind --head`: one commit of the working files of the
/// compartments of the working copy, with the new working files that a pattern of a native
/// compartment claims (open question v).
///
/// It adds those new working files in one transaction, then runs the commit engine on the
/// compartments only, with the default user and the comment `Snapshot at Git commit OID`.
/// The commit writes one check-in C for each compartment with a change, takes in what
/// another working copy recorded first, and writes nothing when no compartment changed.
/// # Arguments
/// * `owner` - The open repository.
/// * `view` - The working copy, as the admission gave it.
/// * `commit` - The full ID of the Git commit.
/// # Returns
/// The lines that name each check-in C, each take-in and the user, and the warnings.
/// # Errors
/// Gives the refusals of the add and of the commit, such as two edits of one working file
/// in a take-in. The add may have tracked new working files before a refusal of the commit.
async fn snapshot(
    owner: &mut crate::storage::LocalOwnerRepository,
    view: &crate::storage::CheckoutView,
    commit: &str,
) -> Result<(Vec<String>, Vec<String>), IssueFailure> {
    use crate::storage::{
        AddOptions, CommitOptions, PrivateRecordingOutcome, PrivateRecordingRequest,
    };
    let (admission, tracking) = (
        crate::vcs_open::limits(),
        crate::vcs_open::tracking_limits(),
    );
    // A commit clears the saved state of undo, and the hook runs at each git commit, so
    // the snapshot keeps that state and records nothing while it exists.
    if owner
        .undo_saved(&view.checkout_id, admission)
        .await
        .map_err(failure_of)?
    {
        return Ok((
            vec![format!(
                "Snapshot at Git commit {commit}: the working copy holds a saved state of gos v undo, which a commit would clear, so the snapshot records no check-in; the point names the check-ins that the working copy shows"
            )],
            Vec::new(),
        ));
    }
    let options = AddOptions {
        compartments_only: true,
        ..AddOptions::default()
    };
    let view = owner
        .add_paths(
            &view.checkout_id,
            &["."],
            &options,
            view,
            admission,
            tracking,
        )
        .await
        .map_err(failure_of)?
        .view;
    let (actor, source) = crate::vcs_user::choose(owner, &view, None)
        .await
        .map_err(boxed_failure)?;
    let tracked = owner
        .tracked_paths(&view.checkout_id, admission, tracking)
        .await
        .map_err(failure_of)?;
    let removed: std::collections::BTreeSet<String> = owner
        .removed_paths(&view.checkout_id, admission, tracking)
        .await
        .map_err(failure_of)?
        .into_iter()
        .collect();
    let paths: Vec<&str> = tracked
        .iter()
        .filter(|path| !removed.contains(*path))
        .map(String::as_str)
        .collect();
    let mut lines = Vec::new();
    let mut warnings = Vec::new();
    // A working copy that tracks no working file has nothing to record.
    let outcome = if tracked.is_empty() {
        PrivateRecordingOutcome::NoChange { view: view.clone() }
    } else {
        let comment = format!("Snapshot at Git commit {commit}");
        // The commit takes its date from the clock in its write transaction, so this date
        // only fills the request, and the commit never records it.
        let date = crate::date_option::resolve(None, false, crate::date_option::clock())
            .unwrap_or_default();
        let request = PrivateRecordingRequest {
            clock: Some(crate::storage::ClockDate {
                allow_future: false,
            }),
            hash_every_file: false,
            expected: &view,
            paths: &paths,
            actor: actor.as_bytes(),
            comment: comment.as_bytes(),
            date: date.as_bytes(),
        };
        let options = CommitOptions {
            compartments_only: true,
            ..CommitOptions::default()
        };
        owner
            .commit_with_options(&view.checkout_id, request, options, admission, tracking)
            .await
            .map_err(failure_of)?
    };
    match outcome {
        PrivateRecordingOutcome::Compartments {
            compartments,
            taken,
            stopped,
            ..
        }
        | PrivateRecordingOutcome::Recorded {
            compartments,
            taken,
            stopped,
            ..
        } => {
            lines.extend(crate::vcs_recording::compartment_lines(&compartments, false, "commit"));
            lines.extend(crate::vcs_recording::taken_lines(&taken, false));
            warnings.extend(stopped.as_deref().map(crate::vcs_recording::stopped_warning));
        }
        PrivateRecordingOutcome::NoChange { .. } => lines.push(format!(
            "Snapshot at Git commit {commit}: no working file of a compartment changed, so it records no check-in"
        )),
    }
    let note = crate::vcs_user::note(&actor, source.as_ref());
    lines.extend(Some(note).filter(|note| !note.is_empty()));
    Ok((lines, warnings))
}

/// Read one commit of the Git worktree of a source, with its parents.
/// # Arguments
/// * `root` - The root of the worktree.
/// * `commit` - The full ID of the commit, in lowercase hex.
/// # Returns
/// The algorithm of the repository and the ID of each parent, in order.
/// # Errors
/// Refuses with status 64 an ID of another length than the IDs of the repository, with
/// status 78 an ID that names no object or an object that is no commit, and with status 74
/// each other failure to read.
fn read_commit(root: &Path, commit: &str) -> Result<(CommitAlgorithm, Vec<String>), IssueFailure> {
    use crate::git_reader::{GitObjectId, GitReadError, GitRepository, Limits, ObjectFormat};
    let git = GitRepository::open(root, Limits::STANDARD).map_err(read_failure)?;
    let format = git.object_format();
    let id = GitObjectId::from_hex(format, commit).map_err(|_| {
        usage(&format!(
            "the Git repository at {} has {} IDs of {} hex digits, so {commit} names no commit of it",
            root.display(),
            format.name(),
            format.id_bytes() * 2
        ))
    })?;
    let read = git.read_commit(&id).map_err(|error| match error {
        GitReadError::ObjectMissing { .. } => refused(format!(
            "the Git repository at {} holds no commit {commit}",
            root.display()
        )),
        GitReadError::NotACommit { kind, .. } => refused(format!(
            "{commit} names a {} of the Git repository at {}, not a commit",
            kind.name(),
            root.display()
        )),
        other => read_failure(other),
    })?;
    let algorithm = match format {
        ObjectFormat::Sha1 => CommitAlgorithm::Sha1,
        ObjectFormat::Sha256 => CommitAlgorithm::Sha256,
    };
    Ok((
        algorithm,
        read.parents()
            .iter()
            .map(|parent| parent.to_hex())
            .collect(),
    ))
}

/// Give the failure of a read of Git that no rule refuses.
/// # Arguments
/// * `error` - The failure of the read.
/// # Returns
/// The failure with status 74.
fn read_failure(error: crate::git_reader::GitReadError) -> IssueFailure {
    IssueFailure::new(74, format!("gossil: {error}"))
}

/// Find the working copy whose locator holds PATH, as each command run there admits it.
/// # Arguments
/// * `owner` - The open repository.
/// * `repository` - The SQLite file of the command.
/// * `path` - PATH, made canonical.
/// # Returns
/// The working copy, or `None` when no `.gossil` folder holds PATH.
/// # Errors
/// Refuses with status 78 each `.gossil` folder at or above PATH that the admission of a
/// command run there refuses, with its reason, so that no point leaves out the check-ins
/// of a working copy.
async fn working_copy(
    owner: &mut crate::storage::LocalOwnerRepository,
    repository: &Path,
    path: &Path,
) -> Result<Option<BoundWorkingCopy>, IssueFailure> {
    use std::os::unix::fs::MetadataExt;
    // A PATH of a working file looks for the marker from its folder, as `change start` does.
    let folder = if path.is_dir() {
        path
    } else {
        path.parent().unwrap_or(path)
    };
    let view = crate::vcs_open::admitted_working_copy(owner, repository, folder)
        .await
        .map_err(|error| {
            refused(format!(
                "the .gossil folder at or above {} holds no working copy that this repository admits: {error}. Run gos v open --repository {} --checkout ID in that folder to bind it again, or give --path a folder of a working copy of this repository",
                folder.display(),
                repository.display()
            ))
        })?;
    let Some(view) = view else {
        return Ok(None);
    };
    let meta = std::fs::metadata(&view.registered_root).map_err(failure_of)?;
    Ok(Some(BoundWorkingCopy {
        checkout_id: view.checkout_id,
        root: view.registered_root.to_string_lossy().into_owned(),
        device: meta.dev().to_string(),
        inode: meta.ino().to_string(),
    }))
}

/// Find the one change that `bind` binds to.
/// # Arguments
/// * `owner` - The open repository.
/// * `change` - CHANGE as given, or `None` for the current change.
/// * `found` - The source of PATH.
/// * `registry_id` - The registry ID of the Git entry of PATH.
/// # Returns
/// The change.
/// # Errors
/// Refuses with status 78 no change, two or more changes, and a change of another source,
/// and gives the refusals of the reads.
async fn bind_target(
    owner: &mut crate::storage::LocalOwnerRepository,
    change: Option<&str>,
    found: &Found,
    registry_id: &str,
) -> Result<ChangeEntry, IssueFailure> {
    let limits = crate::vcs_open::limits();
    let (query_task, changes) = match change {
        None => (
            None,
            owner
                .find_changes(ChangeQuery::Current(&found.source), limits)
                .await
                .map_err(failure_of)?,
        ),
        Some(name) => match name.strip_prefix(TASK) {
            Some(task) => {
                let task = full_task(owner, task).await?;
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
                (Some(task), changes)
            }
            None => (
                None,
                owner
                    .find_changes(ChangeQuery::Key(name), limits)
                    .await
                    .map_err(failure_of)?,
            ),
        },
    };
    let entry = match (changes.as_slice(), change) {
        ([], None) => {
            return Err(refused(format!(
                "the source {} has no current change; gos v change start task:ID --path {} starts one, or name the change",
                found.words,
                found.path.display()
            )));
        }
        (_, Some(name)) => one_change(&changes, query_task, name)?,
        ([one, ..], None) => one.clone(),
    };
    if entry.backend != "git" || entry.repository_id != registry_id {
        return Err(refused(format!(
            "the change {} has the source {}, and {} is in the source {}",
            entry.key,
            source_words(&entry),
            found.path.display(),
            found.words
        )));
    }
    Ok(entry)
}

/// Bind one Git commit to a change in one transaction, after the snapshot of `--head`.
///
/// With `--head` the command first records the snapshot of the working copy at PATH, in
/// transactions of its own, then writes the version and the point. A stop between the two
/// leaves the check-ins C of the snapshot and no point, and the next `bind --head` of the
/// same commit finds no change, records no check-in and writes the point. A commit that the
/// change already has gets no snapshot, so a second bind writes no check-in.
/// # Arguments
/// * `repository` - The repository.
/// * `checkout` - The checkout of the current folder.
/// * `commit` - The commit of `--commit`, or `HEAD` of `--head`.
/// * `change` - CHANGE as given, or `None` for the current change.
/// * `path` - The path of the source.
/// # Returns
/// What the command did.
/// # Errors
/// Refuses with status 78 a PATH in the native history, and for `--head` a working copy at
/// PATH that is not the working copy of the current folder. Gives the refusals of
/// [`find_source`], [`head_commit`], [`read_commit`], [`bind_target`], [`working_copy`],
/// [`snapshot`] and the write.
async fn bind(
    repository: PathBuf,
    checkout: String,
    commit: &Commit,
    change: Option<&str>,
    path: Option<&Path>,
) -> Result<Bound, IssueFailure> {
    let (mut owner, view) = crate::vcs_open::admit_existing(repository.clone(), checkout)
        .await
        .map_err(boxed_failure)?;
    let limits = crate::product::issue::limits();
    let entries = owner
        .source_entries(limits.admission)
        .await
        .map_err(failure_of)?;
    let found = find_source(&entries, &view.checkout_id, &view.registered_root, path)?;
    let (
        ChangeSource::Git {
            registry_id,
            location_id,
        },
        Some(root),
    ) = (&found.source, &found.root)
    else {
        return Err(refused(format!(
            "{} is in the working copy, not in a registered Git worktree; change bind binds a Git commit, and gos v commit --change writes a version of the native history",
            found.path.display()
        )));
    };
    let head = commit;
    let commit = match head {
        Commit::Id(commit) => commit.clone(),
        Commit::Head => {
            nearest_worktree(&found.path, root)?;
            head_commit(root)?
        }
    };
    let commit = commit.as_str();
    let (algorithm, parents) = read_commit(root, commit)?;
    let entry = bind_target(&mut owner, change, &found, registry_id).await?;
    let working = working_copy(&mut owner, &repository, &found.path).await?;
    let mut warnings: Vec<String> = working
        .is_none()
        .then(|| {
            format!(
                "gossil: warning: no working copy of this repository holds {}, so the point names no check-in of a compartment",
                found.path.display()
            )
        })
        .into_iter()
        .collect();
    let mut lines = Vec::new();
    if let (Commit::Head, Some(held)) = (head, &working) {
        // The snapshot writes through the admission of the current folder, so it must be
        // the working copy at PATH.
        if held.checkout_id != view.checkout_id {
            return Err(refused(format!(
                "bind --head records a snapshot of the working copy at {}, which is not the working copy of the current folder; run it in {}",
                held.root, held.root
            )));
        }
        if !entry.versions.iter().any(|known| known == commit) {
            let (snap, stopped) = snapshot(&mut owner, &view, commit).await?;
            lines = snap;
            warnings.extend(stopped);
        }
    }
    let login = crate::product::issue::login()?;
    let now = crate::product::issue::creation("change bind")?;
    let relation = crate::gest_model::primitives::Id::new().to_string();
    let bound = owner
        .bind_change(
            ChangeBind {
                change: &entry.key,
                registry_id,
                algorithm,
                oid: commit,
                parents: &parents,
                working_copy: working.as_ref(),
                current: change.is_none().then_some(location_id.as_str()),
                live: change.is_some_and(|name| name.starts_with(TASK)),
                relation: &relation,
                date: now.date,
                user: &login,
            },
            limits,
        )
        .await
        .map_err(failure_of)?;
    // A bind that writes nothing warns of nothing; the warnings of the snapshot stand.
    if !bound.written && working.is_none() {
        warnings.clear();
    }
    Ok(Bound {
        warnings,
        bound,
        commit: commit.to_owned(),
        snapshot: lines,
    })
}

/// Print the post-commit hook of the Git worktree of PATH, or install it.
///
/// `show` prints the hook and writes nothing. `install` writes the hook file of the common
/// Git directory, then prints where it is and the lines for `.git/info/exclude` (decision
/// 15), which the user adds.
/// # Arguments
/// * `repository` - The repository.
/// * `checkout` - The checkout of the current folder.
/// * `path` - The path of the Git worktree, or `None` for the current folder.
/// * `install` - Install the hook, rather than print it.
/// # Returns
/// The text to print.
/// # Errors
/// Refuses with status 78 a PATH that is in no registered Git worktree, and gives the
/// refusals of [`find_source`] and [`hooks::install`].
async fn hooks(
    repository: PathBuf,
    checkout: String,
    path: Option<&Path>,
    install: bool,
) -> Result<String, IssueFailure> {
    let (mut owner, view) = crate::vcs_open::admit_existing_read(repository.clone(), checkout)
        .await
        .map_err(boxed_failure)?;
    let limits = crate::vcs_open::limits();
    let entries = owner.source_entries(limits).await.map_err(failure_of)?;
    let found = find_source(&entries, &view.checkout_id, &view.registered_root, path)?;
    let (
        Some(root),
        ChangeSource::Git {
            registry_id,
            location_id,
        },
    ) = (&found.root, &found.source)
    else {
        return Err(refused(format!(
            "{} is in no registered Git worktree, so it has no Git hook; register the worktree with gos v source add --backend git --path PATH",
            found.path.display()
        )));
    };
    // Git runs the hook in the root of the worktree, and bind --head finds its working
    // copy from that folder, so a working copy of this repository must hold the root.
    if working_copy(&mut owner, &repository, root).await?.is_none() {
        return Err(refused(format!(
            "no working copy of this repository holds the root {} of the Git worktree, and Git runs the hook there, so bind --head would find no working copy; open a working copy at that root with gos v open --root",
            root.display()
        )));
    }
    let words = hooks::repository_words(&repository)?;
    if !install {
        return Ok(hooks::hook_text(&words));
    }
    let git = crate::git_reader::GitRepository::open(root, crate::git_reader::Limits::STANDARD)
        .map_err(read_failure)?;
    let patterns = owner.claimed_patterns(limits).await.map_err(failure_of)?;
    let first = match hooks::install(
        &git,
        &words,
        &crate::git_reader::HookConfigEnv::from_process(),
    )? {
        hooks::Installed::Written(path) => format!(
            "installed the post-commit hook at {}; each git commit in this repository now runs gos v change bind --head\n",
            path.display()
        ),
        hooks::Installed::Same(path) => format!(
            "the post-commit hook at {} is the hook of Gossil already; nothing to write\n",
            path.display()
        ),
    };
    // The hook file serves every worktree of the common Git directory, so each other
    // location of the entry runs it too, and binds only where a working copy holds it.
    let mut notes = String::new();
    let others = entries
        .iter()
        .filter(|entry| entry.registry_id == *registry_id)
        .flat_map(|entry| entry.locations.iter())
        .filter(|location| location.location_id != *location_id)
        .filter_map(|location| Some((location, location.root_path()?)));
    for (other, root) in others {
        if !matches!(
            working_copy(&mut owner, &repository, &root).await,
            Ok(Some(_))
        ) {
            notes.push_str(&format!(
                "note: the hook also runs in the worktree {} of the location {}, where no working copy of this repository is, so its bind --head fails there; gos v open --root {} opens one\n",
                root.display(),
                other.location_id,
                root.display()
            ));
        }
    }
    Ok(format!(
        "{first}{notes}{}",
        crate::vcs_source::exclude_lines(&patterns)
    ))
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
    find_named(&mut owner, &view, change, path).await
}

/// Read the points that REF of `change show --at` names.
/// # Arguments
/// * `repository` - The repository.
/// * `checkout` - The checkout of the current folder, or `None` for a SQLite file that
///   `--repository` names, which the read opens with no working copy.
/// * `at` - REF.
/// # Returns
/// What the read found.
/// # Errors
/// Gives the refusals of the open, of [`full_task`] and of the read.
async fn show_at(
    repository: PathBuf,
    checkout: Option<String>,
    at: &At,
) -> Result<PointsAt, IssueFailure> {
    let mut owner = match checkout {
        Some(checkout) => {
            crate::vcs_open::admit_existing_read(repository, checkout)
                .await
                .map_err(boxed_failure)?
                .0
        }
        None => crate::vcs_open::open_owner(
            &repository,
            crate::vcs_open::limits(),
            crate::vcs_open::Access::Read,
        )
        .await
        .map_err(failure_of)?,
    };
    let task = match at {
        At::Task(prefix) => Some(full_task(&mut owner, prefix).await?),
        _ => None,
    };
    let at = match (at, &task) {
        (At::Git(oid), _) => AtRef::Git(oid),
        (At::Checkin(hash), _) => AtRef::Checkin(hash),
        (At::Bare(prefix), _) => AtRef::Bare(prefix),
        (At::Task(_), task) => AtRef::Task(task.as_deref().unwrap_or_default()),
    };
    owner
        .points_at(at, crate::vcs_open::limits())
        .await
        .map_err(failure_of)
}

/// Give the words of REF as the user gave it.
/// # Arguments
/// * `at` - REF.
/// # Returns
/// REF with its prefix.
fn at_words(at: &At) -> String {
    match at {
        At::Git(oid) => format!("git:{oid}"),
        At::Checkin(hash) => format!("checkin:{hash}"),
        At::Task(task) => format!("task:{task}"),
        At::Bare(prefix) => prefix.clone(),
    }
}

/// Give the text of `change show --at`.
/// # Arguments
/// * `found` - What the read found.
/// * `at` - REF, for the refusals.
/// # Returns
/// The line `at: REF`, then each point with every member, and below each check-in, and each
/// native version that is the code of its point, the words that say why it is unavailable.
/// # Errors
/// Refuses no match and two or more matches with status 78.
fn at_text(found: PointsAt, at: &At) -> Result<String, IssueFailure> {
    let words = at_words(at);
    let (name, points) = match found {
        PointsAt::Found { name, points } => (name, points),
        PointsAt::NoMatch => {
            return Err(refused(format!(
                "no point names {words}; gos v change show CHANGE lists the points of a change"
            )));
        }
        PointsAt::Withdrawn(withdrawn) => {
            let mut text = format!(
                "gossil: no live point names {words}; each point that names it is withdrawn:"
            );
            for (address, change) in withdrawn {
                text.push_str(&format!("\n  {address} change {change}"));
            }
            return Err(IssueFailure::new(78, text));
        }
        PointsAt::Many(many) => {
            let mut text = format!(
                "gossil: {words} matches more than one Git commit or check-in that a point names; give one of:"
            );
            for each in many {
                text.push_str(&format!("\n  {each}"));
            }
            return Err(IssueFailure::new(78, text));
        }
    };
    let mut text = format!("at: {name}\n");
    for found in points {
        let mut block = String::new();
        for (index, line) in point_text(&found.point, "").lines().enumerate() {
            block.push_str(line);
            if index == 0 {
                block.push_str(&format!(" change {}", found.change));
            }
            block.push('\n');
            // The words of an unavailable check-in stand once below its member: the check-in,
            // or else a native version of it.
            let Some(hash) = line
                .strip_prefix("  checkin ")
                .or_else(|| {
                    line.strip_prefix("  version native ").filter(|oid| {
                        !found.point.members.iter().any(|member| {
                            matches!(member, PointMember::Checkin { checkin, .. } if checkin == oid)
                        })
                    })
                })
                .and_then(|rest| rest.rsplit(' ').next())
            else {
                continue;
            };
            for (_, why) in found
                .unavailable
                .iter()
                .filter(|(checkin, _)| checkin == hash)
            {
                block.push_str(&format!("    {why}\n"));
            }
        }
        text.push_str(&block);
    }
    Ok(text)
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
    if !entry.title.is_empty() {
        text.push_str(&format!("title: {}\n", entry.title));
    }
    for task in &entry.tasks {
        text.push_str(&format!("task: {task}\n"));
    }
    text.push_str(&format!(
        "source: {}\nprivacy: private\n",
        source_words(entry)
    ));
    match &entry.done {
        None => text.push_str("done: no\n"),
        Some(finished) if finished.is_empty() => text.push_str("done: yes, with no version\n"),
        Some(finished) => {
            text.push_str("done: yes, with the versions\n");
            for oid in finished {
                text.push_str(&format!("  {} {oid}\n", entry.backend));
            }
        }
    }
    if !entry.body.is_empty() {
        text.push_str("description:\n");
        for line in entry.body.lines() {
            text.push_str(&format!("  {line}\n"));
        }
    }
    let (withdrawn, live): (Vec<&PointEntry>, Vec<&PointEntry>) =
        entry.points.iter().partition(|point| point.withdrawn);
    if entry.versions.is_empty() && entry.points.is_empty() {
        text.push_str("points: none yet\n");
        return text;
    }
    if !entry.versions.is_empty() {
        text.push_str("versions:\n");
        for oid in &entry.versions {
            text.push_str(&format!("  {} {oid}\n", entry.backend));
        }
    }
    if live.is_empty() {
        text.push_str("points: none live\n");
    } else {
        text.push_str("points:\n");
        for point in live {
            text.push_str(&point_text(point, "  "));
        }
    }
    // Exact history keeps a withdrawn point, and current navigation leaves it out (CMP-T16).
    if !withdrawn.is_empty() {
        text.push_str("withdrawn points:\n");
        for point in withdrawn {
            text.push_str(&point_text(point, "  "));
        }
    }
    text
}

/// Give the lines of one point: its address, then each member below it.
/// # Arguments
/// * `point` - The point.
/// * `indent` - The indent of the line of the address.
/// # Returns
/// The lines.
fn point_text(point: &PointEntry, indent: &str) -> String {
    let mut text = format!("{indent}{}\n", point.address);
    for member in &point.members {
        text.push_str(&format!("{indent}  {}\n", member_words(member)));
    }
    text
}

/// Give the text of `change bind`.
/// # Arguments
/// * `done` - What the command did.
/// # Returns
/// The text to print.
fn bound_text(done: &Bound) -> String {
    let first = if done.bound.written {
        format!(
            "bound the Git commit {} to the change {}, private\n",
            done.commit, done.bound.change
        )
    } else {
        format!(
            "the change {} already has the Git commit {}; nothing to write\n",
            done.bound.change, done.commit
        )
    };
    let mut text = String::new();
    for line in &done.snapshot {
        text.push_str(line);
        text.push('\n');
    }
    format!("{text}{first}{}", point_text(&done.bound.point, ""))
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
/// Gives the refusals of [`one_change`].
fn show_text(
    found: &[ChangeEntry],
    task: Option<String>,
    change: &str,
) -> Result<String, IssueFailure> {
    one_change(found, task, change).map(|entry| shown(&entry))
}

/// Give the one change that CHANGE names.
/// # Arguments
/// * `found` - The changes that CHANGE names.
/// * `task` - The full Gest ID of the task for `task:ID`.
/// * `change` - CHANGE as given.
/// # Returns
/// The change.
/// # Errors
/// Refuses no change and two or more changes with status 78.
fn one_change(
    found: &[ChangeEntry],
    task: Option<String>,
    change: &str,
) -> Result<ChangeEntry, IssueFailure> {
    match (found, task) {
        ([one], _) => Ok(one.clone()),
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
        Request::New {
            repository,
            path,
            text,
        } => {
            let text = read_text(text)?;
            let (repository, checkout) =
                crate::vcs_open::infer_selection(repository, None).map_err(boxed_failure)?;
            let (key, words) = runtime.block_on(crate::vcs_open::retry_locked(
                || new_change(repository.clone(), checkout.clone(), path.as_deref(), &text),
                locked,
            ))?;
            Ok(format!(
                "made the change {key}, with no task, source {words}, private\ncurrent change: {key}\n"
            ))
        }
        Request::Describe {
            repository,
            change,
            path,
            text,
        } => {
            let text = read_text(text)?;
            let (repository, checkout) =
                crate::vcs_open::infer_selection(repository, None).map_err(boxed_failure)?;
            let (key, written) = runtime.block_on(crate::vcs_open::retry_locked(
                || {
                    describe(
                        repository.clone(),
                        checkout.clone(),
                        &change,
                        path.as_deref(),
                        &text,
                    )
                },
                locked,
            ))?;
            Ok(if written {
                format!("described the change {key}\n")
            } else {
                format!("the change {key} already has that description; nothing to write\n")
            })
        }
        Request::Done {
            repository,
            change,
            path,
        } => {
            let (repository, checkout) =
                crate::vcs_open::infer_selection(repository, None).map_err(boxed_failure)?;
            let (key, finished) = runtime.block_on(crate::vcs_open::retry_locked(
                || {
                    done(
                        repository.clone(),
                        checkout.clone(),
                        &change,
                        path.as_deref(),
                    )
                },
                locked,
            ))?;
            Ok(done_text(&key, &finished))
        }
        Request::Bind {
            repository,
            commit,
            change,
            path,
        } => {
            let (repository, checkout) =
                crate::vcs_open::infer_selection(repository, None).map_err(boxed_failure)?;
            let done = runtime.block_on(crate::vcs_open::retry_locked(
                || {
                    bind(
                        repository.clone(),
                        checkout.clone(),
                        &commit,
                        change.as_deref(),
                        path.as_deref(),
                    )
                },
                locked,
            ))?;
            for warning in &done.warnings {
                eprintln!("{warning}");
            }
            Ok(bound_text(&done))
        }
        Request::Link {
            repository,
            change,
            path,
            checkins,
            versions,
            tasks,
        } => {
            let (repository, checkout) =
                crate::vcs_open::infer_selection(repository, None).map_err(boxed_failure)?;
            let args = LinkArgs {
                change: &change,
                path: path.as_deref(),
                checkins: &checkins,
                versions: &versions,
                tasks: &tasks,
            };
            let done = runtime.block_on(crate::vcs_open::retry_locked(
                || link(repository.clone(), checkout.clone(), &args),
                locked,
            ))?;
            Ok(linked_text(&done))
        }
        Request::Unlink { repository, point } => {
            let (repository, checkout) =
                crate::vcs_open::infer_selection(repository, None).map_err(boxed_failure)?;
            let done = runtime.block_on(crate::vcs_open::retry_locked(
                || unlink(repository.clone(), checkout.clone(), &point),
                locked,
            ))?;
            Ok(unlinked_text(&done))
        }
        Request::Hooks {
            repository,
            path,
            install,
        } => {
            let (repository, checkout) =
                crate::vcs_open::infer_selection(repository, None).map_err(boxed_failure)?;
            runtime.block_on(crate::vcs_open::retry_locked(
                || {
                    hooks(
                        repository.clone(),
                        checkout.clone(),
                        path.as_deref(),
                        install,
                    )
                },
                locked,
            ))
        }
        Request::ShowAt { repository, at } => {
            // A given SQLite file needs no working copy, so a copy of it alone reads too.
            let selection = match repository {
                Some(repository) => (repository, None),
                None => {
                    let (repository, checkout) =
                        crate::vcs_open::infer_selection(None, None).map_err(boxed_failure)?;
                    (repository, Some(checkout))
                }
            };
            let found = runtime.block_on(crate::vcs_open::retry_locked(
                || show_at(selection.0.clone(), selection.1.clone(), &at),
                locked,
            ))?;
            at_text(found, &at)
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
    use crate::storage::PointAt;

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

    /// A body over the limit, a body that is not UTF-8, a FILE that cannot be read and a
    /// value that is not UTF-8 are refused with their statuses.
    #[test]
    fn a_bad_description_is_refused() {
        use std::os::unix::ffi::OsStringExt;
        assert_eq!(read_body(&Body::Text("abc".into()), 3).unwrap(), "abc");
        assert_eq!(
            read_body(&Body::Text("abcd".into()), 3).unwrap_err().status,
            64
        );
        let folder = std::env::temp_dir();
        let failure = read_body(&Body::File(folder), 100).unwrap_err();
        assert_eq!(failure.status, 74, "{}", failure.message);
        let mut bad = args(&["new", "--title"]);
        bad.push(OsString::from_vec(vec![0xff]));
        assert_eq!(request(&bad).unwrap_err().status, 64);
    }

    #[test]
    fn change_refuses_bad_arguments() {
        for (bad, status) in [
            (vec![], 64),
            (vec!["frob"], 64),
            (vec!["bind"], 64),
            (vec!["bind", "--commit", "abc"], 64),
            (vec!["bind", "--commit", &"g".repeat(40)], 64),
            (vec!["bind", "--commit", &"a".repeat(41)], 64),
            (vec!["bind", "--commit", &"a".repeat(40), "ABC"], 64),
            (vec!["bind", "--commit", &"a".repeat(40), "task:"], 64),
            (vec!["bind", "--head", "--head"], 64),
            (vec!["bind", "--head", "--commit", &"a".repeat(40)], 64),
            (vec!["hooks"], 64),
            (vec!["hooks", "frob"], 64),
            (vec!["hooks", "show", "--frob"], 64),
            (vec!["hooks", "show", "--path"], 64),
            (vec!["hooks", "show", "--path", "a", "--path", "b"], 64),
            (vec!["hooks", "show", "--hook", "post-commit"], 64),
            (vec!["hooks", "install"], 64),
            (vec!["hooks", "install", "--hook", "pre-commit"], 64),
            (vec!["hooks", "install", "--hook", "post-rewrite"], 69),
            (vec!["bind", "--commit", &"a".repeat(40), "--at", "x"], 64),
            (vec!["done"], 64),
            (vec!["link"], 64),
            (vec!["link", "kkk"], 64),
            (vec!["link", "ABC", "--version", "abcd"], 64),
            (vec!["link", "task:", "--version", "abcd"], 64),
            (vec!["link", "kkk", "--version", "abc"], 64),
            (vec!["link", "kkk", "--version", "xyzw"], 64),
            (vec!["link", "kkk", "--version"], 64),
            (vec!["link", "kkk", "--checkin", "agent:"], 64),
            (vec!["link", "kkk", "--checkin", ":abcd"], 64),
            (vec!["link", "kkk", "--checkin", &"a".repeat(65)], 64),
            (vec!["link", "kkk", "--task", "ABC"], 64),
            (vec!["link", "kkk", "lll", "--task", "kkk"], 64),
            (vec!["link", "kkk", "--frob", "--task", "kkk"], 64),
            (vec!["link", "kkk", "--path", "a", "--path", "b"], 64),
            (
                vec!["link", "kkk", "--repository", "a", "--repository=b"],
                64,
            ),
            (vec!["link", "--task", "kkk"], 64),
            (vec!["unlink"], 64),
            (vec!["unlink", "abcdef0123"], 64),
            (vec!["unlink", "point:abcdef012"], 64),
            (vec!["unlink", "point:abcdef012g"], 64),
            (vec!["unlink", &format!("point:{}", "a".repeat(65))], 64),
            (vec!["unlink", "point:abcdef0123", "point:abcdef0124"], 64),
            (vec!["unlink", "point:abcdef0123", "--frob"], 64),
            (vec!["unlink", "--repository", "a", "--repository", "b"], 64),
            (vec!["unlink", "--repository"], 64),
            (vec!["done", "kkk", "--version", "x"], 69),
            (vec!["new", "--issue", "x"], 69),
            (vec!["new", "--parent=x"], 69),
            (vec!["new", "kkk"], 64),
            (vec!["new", "--title"], 64),
            (vec!["new", "-M", ""], 64),
            (vec!["new", "-m", "a", "-M", "f"], 64),
            (vec!["new", "--title", "a", "--title=b"], 64),
            (vec!["describe", "kkk"], 64),
            (vec!["describe", "ABC", "-m", "x"], 64),
            (vec!["describe", "-m", "x"], 64),
            (vec!["done", "kkk", "-m", "x"], 64),
            (vec!["show", "kkk", "--title", "x"], 64),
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
            (vec!["show", "kkk", "--at", "abcd"], 64),
            (vec!["show", "--at", "abcd", "--path", "w"], 64),
            (vec!["show", "--at", "abc"], 64),
            (vec!["show", "--at", "git:xyz1"], 64),
            (vec!["show", "--at", "checkin:"], 64),
            (vec!["show", "--at", "task:ABC"], 64),
            (vec!["show", "--at", "point:abcdef0123"], 64),
            (vec!["show", "--at"], 64),
            (vec!["show", "--at="], 64),
            (vec!["show", "--at", "abcd", "--at", "abce"], 64),
            (vec!["bind", "--head=x"], 64),
            (vec!["hooks", "show", "--frob=1"], 64),
        ] {
            let failure = request(&args(&bad)).unwrap_err();
            assert_eq!(failure.status, status, "{bad:?}");
        }
    }

    /// Link takes the change, each member and the options, in any order and with `=VALUE`,
    /// and unlink takes one address.
    #[test]
    fn change_parses_link_and_unlink() {
        let request = |values: &[&str]| request(&args(values)).unwrap();
        assert_eq!(
            request(&[
                "link",
                "--checkin",
                "agent:ABCD",
                "task:kkk",
                "--checkin=a:b:abcdef",
                "--version",
                "0123",
                "--task=kk",
                "--path",
                "web",
                "--repository=r",
                "--checkin",
                "beef",
            ]),
            Request::Link {
                repository: Some(PathBuf::from("r")),
                change: "task:kkk".into(),
                path: Some(PathBuf::from("web")),
                checkins: vec![
                    (Some("agent".into()), "abcd".into()),
                    (Some("a:b".into()), "abcdef".into()),
                    (None, "beef".into()),
                ],
                versions: vec!["0123".into()],
                tasks: vec!["kk".into()],
            }
        );
        assert_eq!(
            request(&["unlink", "--repository", "r", "point:ABCDEF0123"]),
            Request::Unlink {
                repository: Some(PathBuf::from("r")),
                point: "abcdef0123".into(),
            }
        );
        assert_eq!(request(&["link", "--help"]), Request::Help);
        assert_eq!(request(&["unlink", "-h"]), Request::Help);
    }

    /// Link and unlink refuse an argument that is not UTF-8, with status 64.
    #[test]
    fn link_and_unlink_refuse_bytes_that_are_not_utf8() {
        use std::os::unix::ffi::OsStringExt;
        for verb in ["link", "unlink"] {
            let failure =
                request(&[OsString::from(verb), OsString::from_vec(vec![0xff, 0xfe])]).unwrap_err();
            assert_eq!(failure.status, 64, "{verb}");
        }
    }

    /// Link and unlink print what they wrote, or that they wrote nothing.
    #[test]
    fn link_and_unlink_print_what_they_did() {
        let point = PointEntry {
            withdrawn: false,
            payload: "f4".repeat(32),
            address: "point:f4f4f4f4f4".into(),
            members: vec![PointMember::Checkin {
                compartment: "main".into(),
                checkin: "cd".into(),
            }],
        };
        let mut done = PointWritten {
            change: "kkk".into(),
            written: true,
            point,
        };
        assert!(
            linked_text(&done)
                .starts_with("linked a point to the change kkk, private\npoint:f4f4f4f4f4"),
            "{}",
            linked_text(&done)
        );
        assert_eq!(
            unlinked_text(&done),
            "withdrew point:f4f4f4f4f4 of the change kkk, private; the history keeps it\n"
        );
        done.written = false;
        assert!(
            linked_text(&done).starts_with(
                "the change kkk has a live point with these members; nothing to write\n"
            )
        );
        assert_eq!(
            unlinked_text(&done),
            "point:f4f4f4f4f4 of the change kkk is withdrawn already; nothing to write\n"
        );
    }

    /// Show takes `--at` with each form of REF, and each option takes `=VALUE` too.
    #[test]
    fn change_parses_show_at_and_inline_values() {
        let at = |text: &str| request(&args(&["show", &format!("--at={text}")])).unwrap();
        let show = |at: At| Request::ShowAt {
            repository: None,
            at,
        };
        assert_eq!(at("git:ABCD"), show(At::Git("abcd".into())));
        assert_eq!(at("checkin:0f0f0f"), show(At::Checkin("0f0f0f".into())));
        assert_eq!(at("task:kkq"), show(At::Task("kkq".into())));
        assert_eq!(at("09A6"), show(At::Bare("09a6".into())));
        assert_eq!(
            request(&args(&["show", "--at", "git:abcd", "--repository", "r"])).unwrap(),
            Request::ShowAt {
                repository: Some(PathBuf::from("r")),
                at: At::Git("abcd".into()),
            }
        );
        let oid = "a".repeat(40);
        assert_eq!(
            request(&args(&["bind", &format!("--commit={oid}"), "--path=web"])).unwrap(),
            Request::Bind {
                repository: None,
                commit: Commit::Id(oid),
                change: None,
                path: Some(PathBuf::from("web")),
            }
        );
        assert_eq!(
            request(&args(&[
                "hooks",
                "install",
                "--hook=post-commit",
                "--repository=r"
            ]))
            .unwrap(),
            Request::Hooks {
                repository: Some(PathBuf::from("r")),
                path: None,
                install: true,
            }
        );
        assert_eq!(split_flag("-x=1"), ("-x=1", None));
        assert_eq!(split_flag("a=b"), ("a=b", None));
    }

    /// Show `--at` prints each point with its change, and the reasons of each unavailable
    /// check-in below it. It refuses no match and several matches with status 78.
    #[test]
    fn at_text_prints_the_points_or_refuses() {
        let point = PointEntry {
            withdrawn: false,
            payload: "f4".repeat(32),
            address: "point:f4f4f4f4f4".into(),
            members: vec![
                PointMember::Version {
                    backend: "git".into(),
                    oid: "ab".into(),
                },
                PointMember::Checkin {
                    compartment: "my agent".into(),
                    checkin: "cd".into(),
                },
                PointMember::Checkin {
                    compartment: "notes".into(),
                    checkin: "ef".into(),
                },
                PointMember::State {
                    task: "mmmm".into(),
                },
            ],
        };
        let found = PointsAt::Found {
            name: "git:ab".into(),
            points: vec![PointAt {
                change: "kkkq".into(),
                point,
                unavailable: vec![
                    ("cd".into(), "unavailable: a.md, purged on X".into()),
                    ("cd".into(), "unavailable: b.md".into()),
                ],
            }],
        };
        assert_eq!(
            at_text(found, &At::Bare("ab".into())).unwrap(),
            "at: git:ab\npoint:f4f4f4f4f4 change kkkq\n  version git ab\n  checkin my agent cd\n    unavailable: a.md, purged on X\n    unavailable: b.md\n  checkin notes ef\n  task mmmm\n"
        );
        let none = at_text(PointsAt::NoMatch, &At::Task("kkk".into())).unwrap_err();
        assert_eq!(none.status, 78);
        assert!(
            none.message.contains("no point names task:kkk"),
            "{}",
            none.message
        );
        let many = at_text(
            PointsAt::Many(vec!["git:abcd1".into(), "checkin:abcd2".into()]),
            &At::Bare("abcd".into()),
        )
        .unwrap_err();
        assert_eq!(many.status, 78);
        assert!(
            many.message
                .ends_with("give one of:\n  git:abcd1\n  checkin:abcd2"),
            "{}",
            many.message
        );
        for (at, words) in [
            (At::Git("a".into()), "git:a"),
            (At::Checkin("b".into()), "checkin:b"),
            (At::Task("k".into()), "task:k"),
            (At::Bare("c".into()), "c"),
        ] {
            assert_eq!(at_words(&at), words);
        }
    }

    /// Bind takes `--commit` in any letter case, `--path`, and CHANGE as a key, a prefix or
    /// `task:ID`, or no CHANGE at all.
    #[test]
    fn change_parses_bind() {
        let upper = "AB".repeat(20);
        assert_eq!(
            request(&args(&["bind", "--commit", &upper, "--path", "web"])).unwrap(),
            Request::Bind {
                repository: None,
                commit: Commit::Id("ab".repeat(20)),
                change: None,
                path: Some(PathBuf::from("web")),
            }
        );
        let long = "c".repeat(64);
        for change in ["kkq", "task:kkq"] {
            assert_eq!(
                request(&args(&["bind", change, "--commit", &long])).unwrap(),
                Request::Bind {
                    repository: None,
                    commit: Commit::Id(long.clone()),
                    change: Some(change.into()),
                    path: None,
                }
            );
        }
    }

    /// Bind takes `--head` in place of `--commit`, and hooks take `show` and `install`.
    #[test]
    fn change_parses_bind_head_and_hooks() {
        assert_eq!(
            request(&args(&["bind", "--head", "--path", "web", "task:kkq"])).unwrap(),
            Request::Bind {
                repository: None,
                commit: Commit::Head,
                change: Some("task:kkq".into()),
                path: Some(PathBuf::from("web")),
            }
        );
        assert_eq!(
            request(&args(&["hooks", "show", "--repository", "r"])).unwrap(),
            Request::Hooks {
                repository: Some(PathBuf::from("r")),
                path: None,
                install: false,
            }
        );
        assert_eq!(
            request(&args(&[
                "hooks",
                "install",
                "--hook",
                "post-commit",
                "--path",
                "w"
            ]))
            .unwrap(),
            Request::Hooks {
                repository: None,
                path: Some(PathBuf::from("w")),
                install: true,
            }
        );
        for help in [&["hooks", "-h"][..], &["hooks", "show", "--help"][..]] {
            assert_eq!(request(&args(help)).unwrap(), Request::Help);
        }
        use std::os::unix::ffi::OsStringExt;
        let bad = vec![
            OsString::from("hooks"),
            OsString::from("show"),
            OsString::from_vec(vec![0xff]),
        ];
        assert_eq!(request(&bad).unwrap_err().status, 64);
    }

    /// Bind prints the point that it wrote or found, with each member below its address.
    #[test]
    fn bound_text_names_the_point_and_its_members() {
        let point = PointEntry {
            withdrawn: false,
            payload: "f4".repeat(32),
            address: "point:f4f4f4f4f4".into(),
            members: vec![
                PointMember::Version {
                    backend: "git".into(),
                    oid: "ab".into(),
                },
                PointMember::Checkin {
                    compartment: "agent".into(),
                    checkin: "cd".into(),
                },
                PointMember::State {
                    task: "mmmm".into(),
                },
            ],
        };
        let mut done = Bound {
            bound: ChangeBound {
                change: "kkkq".into(),
                written: true,
                point: point.clone(),
            },
            commit: "ab".into(),
            warnings: Vec::new(),
            snapshot: Vec::new(),
        };
        let members = "point:f4f4f4f4f4\n  version git ab\n  checkin agent cd\n  task mmmm\n";
        assert_eq!(
            bound_text(&done),
            format!("bound the Git commit ab to the change kkkq, private\n{members}")
        );
        done.bound.written = false;
        assert_eq!(
            bound_text(&done),
            format!("the change kkkq already has the Git commit ab; nothing to write\n{members}")
        );
        done.snapshot = vec!["one".into(), "two".into()];
        assert!(bound_text(&done).starts_with("one\ntwo\nthe change kkkq"));
        let entry = ChangeEntry {
            key: "kkkq".into(),
            ticket: "ab".into(),
            backend: "git".into(),
            repository_id: "llll".into(),
            label: Some("web".into()),
            title: String::new(),
            body: String::new(),
            tasks: vec!["mmmm".into()],
            done: None,
            versions: vec!["ab".into()],
            points: vec![point],
        };
        assert_eq!(
            shown(&entry),
            format!(
                "change: kkkq\ntask: mmmm\nsource: git web (llll)\nprivacy: private\ndone: no\nversions:\n  git ab\npoints:\n  {}",
                members.replace("\n  ", "\n    ")
            )
        );
    }

    #[test]
    fn show_prints_the_fields_and_no_points() {
        let entry = ChangeEntry {
            key: "kkkk".into(),
            ticket: "ab".into(),
            backend: "git".into(),
            repository_id: "llll".into(),
            label: Some("web".into()),
            title: String::new(),
            body: String::new(),
            tasks: vec!["mmmm".into()],
            done: None,
            versions: Vec::new(),
            points: Vec::new(),
        };
        assert_eq!(
            shown(&entry),
            "change: kkkk\ntask: mmmm\nsource: git web (llll)\nprivacy: private\ndone: no\npoints: none yet\n"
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
            title: String::new(),
            body: String::new(),
            tasks: vec!["mmmm".into()],
            done: None,
            versions: Vec::new(),
            points: Vec::new(),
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
