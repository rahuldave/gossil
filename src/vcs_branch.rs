//! Adapt `gos v branch`, which reads the branches of a repository and writes private
//! and shared branches.
//!
//! `list`, `current` and `info` read the branches and change nothing. `new` writes a
//! private branch, or a shared one with `--scope shared`. `close` and `reopen` mark the
//! leaves of both scopes.
//!
//! Each subcommand reads the repository and the checkout from the locator of the
//! current folder, as the other `vcs` commands do, and prints the lines of `fossil branch`. As in Fossil, the options
//! may come before or after the subcommand. With no subcommand, `branch` lists the open
//! branches. `list` marks the branch of the checkout with `*` and a private branch with
//! `#`.
//!
//! `close` and `reopen` write one public control artifact for the leaves of shared
//! branches and one private control artifact for the leaves of private branches. The
//! subcommands `hide`, `unhide` and `lsh` exit 69, as does a Fossil flag that this build
//! lacks.
//!
//! `new`, `close` and `reopen` take the clock in UTC as their date without
//! `--date-override`, or with `now`, or one millisecond after the newest check-in or
//! control artifact when the clock does not pass it. The write transaction chooses that
//! date, through [`crate::storage::ClockDate`]. A date more than one day after the clock
//! needs `--allow-future`. Without `--user`, a write takes the default user, through
//! [`crate::vcs_user`], and prints `User: NAME (from SOURCE)`.
//!
//! `reopen` then prints the `NOTE:` of `tag add`, from [`crate::vcs_tag`], a dry run
//! included. It prints the `NOTE:` for each tag of each leaf that it reopens, when a later
//! commit of notes alone or a capture can change the notes of the tag.
//!
//! ## Recommendations
//! Keep the output lines of Fossil, so that a person who knows Fossil reads them.
use crate::storage::{
    BranchInfo, BranchListRequest, BranchMarkRequest, BranchNewRequest, BranchState,
};
use std::{ffi::OsString, io::Write, path::PathBuf};

/// Preserve grammar, admission, storage and output failures.
type Error = Box<dyn std::error::Error>;

/// The grammar of the command.
const USAGE: &str = "Usage: gossil vcs branch list|ls [--repository REPO] [--checkout ID] [-a|--all] [-c|--closed] [-p] [-r] [-t] [GLOB]\n       gossil vcs branch current [--repository REPO] [--checkout ID]\n       gossil vcs branch info [--repository REPO] [--checkout ID] NAME ...\n       gossil vcs branch new [--repository REPO] [--checkout ID] [--user USER] [--date-override DATE] [--allow-future] [--private|--scope shared] [-n|--dry-run] NAME BASIS\n       gossil vcs branch close|reopen [--repository REPO] [--checkout ID] [--user USER] [--date-override DATE] [--allow-future] [-n|--dry-run] [-v|--verbose] NAME ...";

/// The flags of `fossil branch list` that this build refuses with status 69.
const REFUSED: &[&str] = &[
    "-m",
    "--merged",
    "-M",
    "--unmerged",
    "--self",
    "--username",
    "--users",
];

/// The flags of `fossil branch new`, `close` and `reopen` that this build refuses with
/// status 69.
const WRITE_REFUSED: &[&str] = &["--bgcolor", "--nosign", "--user-override"];

/// The subcommands of `fossil branch` that this build refuses with status 69.
const LATER: &[&str] = &["hide", "unhide", "lsh"];

/// The subcommands of this build.
const NAMES: &[&str] = &["list", "ls", "current", "info", "new", "close", "reopen"];

/// The options that take a value, so that the value is never read as the subcommand.
const VALUED: &[&str] = &[
    "--repository",
    "--checkout",
    "--user",
    "--date-override",
    "--scope",
];

/// The subcommand and its options.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Subcommand {
    /// `list` or `ls`, with which branches, the order and a pattern.
    List {
        /// Which branches.
        state: BranchState,
        /// Only private branches.
        private_only: bool,
        /// Newest first.
        by_time: bool,
        /// Reverse the order.
        reverse: bool,
        /// The pattern of the names.
        glob: Option<String>,
    },
    /// `current`.
    Current,
    /// `info`, with its names.
    Info(Vec<String>),
    /// `new`, with the name and the basis.
    New {
        /// The name of the new branch.
        name: String,
        /// The version name of the basis.
        basis: String,
        /// True for `--scope shared`, which makes a shared branch.
        shared: bool,
    },
    /// `close` or `reopen`, with the names.
    Mark {
        /// True for `close`.
        close: bool,
        /// The names of the branches or check-ins.
        names: Vec<String>,
        /// `-v`: name each branch that the command marks.
        verbose: bool,
    },
}

/// The user, the date and the dry run of a subcommand that writes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct WriteOptions {
    /// The user of the new artifact.
    user: Option<String>,
    /// Its date as given, or `None` for the clock.
    date: Option<String>,
    /// `--allow-future`: let a date more than one day after the clock pass. With no
    /// date, let the command take the millisecond after a newest date that is more
    /// than one day after the clock.
    allow_future: bool,
    /// Roll back at the end.
    dry_run: bool,
}

/// The parsed command line.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Options {
    /// The repository path.
    repository: PathBuf,
    /// The checkout identity.
    checkout: String,
    /// The subcommand.
    subcommand: Subcommand,
    /// The user, the date and the dry run of `new`, `close` and `reopen`.
    write: WriteOptions,
}

/// Take the subcommand out of the arguments, as Fossil reads it after the options.
/// # Arguments
/// * `args` - The arguments after `branch`.
/// # Returns
/// The subcommand, `list` when there is none, and the other arguments.
/// # Errors
/// Refuses a subcommand that is not UTF-8.
fn split_subcommand(args: &[OsString]) -> Result<(String, Vec<&OsString>), Error> {
    let mut rest = Vec::new();
    let mut name = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let text = arg.to_str();
        if text.is_some_and(|text| VALUED.contains(&text)) {
            rest.push(arg);
            if let Some(value) = iter.next() {
                rest.push(value);
            }
            continue;
        }
        if name.is_none() && !arg.as_encoded_bytes().starts_with(b"-") {
            name = Some(text.ok_or("branch arguments must be UTF-8")?.to_owned());
            continue;
        }
        rest.push(arg);
    }
    Ok((name.unwrap_or_else(|| "list".to_owned()), rest))
}

/// Parse the arguments of `branch`.
/// # Arguments
/// * `args` - The arguments after `branch`.
/// # Returns
/// The options, or `None` for help.
/// # Errors
/// Refuses a subcommand or a Fossil flag that this build lacks (as
/// [`crate::storage::Unsupported`]), an unknown subcommand, an unknown or repeated
/// option, a wrong count of names, a missing value and a value that is not UTF-8.
#[allow(
    clippy::too_many_lines,
    reason = "one parser reads the options of each subcommand of branch"
)]
fn options(args: &[OsString]) -> Result<Option<Options>, Error> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok(None);
    }
    let (name, rest) = split_subcommand(args)?;
    let name = name.as_str();
    if LATER.contains(&name) {
        return Err(Box::new(crate::storage::Unsupported(format!(
            "gossil: branch {name} is not supported in this build"
        ))));
    }
    if !NAMES.contains(&name) {
        return Err(format!(
            "branch subcommand should be one of: close current info list ls new reopen\n{USAGE}"
        )
        .into());
    }
    let list = matches!(name, "list" | "ls");
    let writes = matches!(name, "new" | "close" | "reopen");
    let mark = matches!(name, "close" | "reopen");
    let (mut repository, mut checkout) = (None, None);
    let mut state = BranchState::Open;
    let (mut all, mut closed, mut private_only, mut by_time, mut reverse) =
        (false, false, false, false, false);
    let (mut private, mut verbose, mut nosync, mut scope) = (false, false, false, false);
    let mut shared = false;
    let mut write = WriteOptions::default();
    let mut positional = Vec::new();
    let mut args = rest.into_iter();
    while let Some(arg) = args.next() {
        if list && let Some(flag) = crate::vcs_open::refused_flag(arg, REFUSED) {
            return Err(Box::new(crate::storage::Unsupported(format!(
                "gossil: branch list does not support {flag} in this build"
            ))));
        }
        if writes && let Some(flag) = crate::vcs_open::refused_flag(arg, WRITE_REFUSED) {
            let hint = if flag == "--user-override" {
                "; give the user with --user"
            } else {
                ""
            };
            return Err(Box::new(crate::storage::Unsupported(format!(
                "gossil: branch {name} does not support {flag} in this build{hint}"
            ))));
        }
        let text = arg.to_str().ok_or("branch arguments must be UTF-8")?;
        if name == "new" && text == "-c" {
            return Err(Box::new(crate::storage::Unsupported(
                "gossil: branch new does not support -c (--bgcolor) in this build".to_owned(),
            )));
        }
        let once = |seen: &mut bool| {
            if std::mem::replace(seen, true) {
                Err(format!("duplicate branch option {text}\n{USAGE}"))
            } else {
                Ok(())
            }
        };
        match text {
            "--repository" if repository.is_none() => {
                repository = Some(PathBuf::from(
                    args.next().ok_or("--repository requires REPO")?,
                ));
            }
            "--checkout" if checkout.is_none() => {
                let value = args
                    .next()
                    .ok_or("--checkout requires ID")?
                    .to_str()
                    .ok_or("checkout ID must be UTF-8")?;
                if value.is_empty() || value.len() > 1024 || value.contains('\0') {
                    return Err("checkout identity limit or spelling".into());
                }
                checkout = Some(value.to_owned());
            }
            "--user" if writes && write.user.is_none() => {
                let value = args
                    .next()
                    .ok_or("--user requires USER")?
                    .to_str()
                    .ok_or("branch user must be UTF-8")?;
                if value.is_empty()
                    || value.len() > crate::vcs_open::ACTOR_BYTES
                    || value.contains('\0')
                {
                    return Err("branch user limit".into());
                }
                write.user = Some(value.to_owned());
            }
            "--date-override" if writes && write.date.is_none() => {
                let value = args
                    .next()
                    .ok_or("--date-override requires DATE")?
                    .to_str()
                    .ok_or("branch date must be UTF-8")?;
                if value.is_empty() || value.len() > 64 || value.contains('\0') {
                    return Err("branch date limit".into());
                }
                crate::date_option::resolve(Some(value), true, crate::date_option::clock())?;
                write.date = Some(value.to_owned());
            }
            "--scope" if name == "new" => {
                once(&mut scope)?;
                match args.next().and_then(|value| value.to_str()) {
                    Some("private") => (),
                    Some("shared") => shared = true,
                    _ => return Err("--scope requires private or shared".into()),
                }
            }
            "--private" if name == "new" => once(&mut private)?,
            // Gossil has no autosync, so --nosync changes nothing.
            "--nosync" if name == "new" => once(&mut nosync)?,
            "-n" | "--dry-run" if writes => once(&mut write.dry_run)?,
            "--allow-future" if writes => once(&mut write.allow_future)?,
            "-v" | "--verbose" if mark => once(&mut verbose)?,
            "-a" | "--all" if list => {
                once(&mut all)?;
                state = BranchState::All;
            }
            "-c" | "--closed" if list => once(&mut closed)?,
            "-p" if list => once(&mut private_only)?,
            "-t" if list => once(&mut by_time)?,
            "-r" if list => once(&mut reverse)?,
            _ if !text.starts_with('-')
                && (name != "list" && name != "ls" || positional.is_empty()) =>
            {
                positional.push(text.to_owned());
            }
            _ if !text.starts_with('-') => {
                return Err(format!("branch {name} takes at most one GLOB\n{USAGE}").into());
            }
            _ => {
                return Err(format!("unknown or duplicate branch option {text}\n{USAGE}").into());
            }
        }
    }
    // As in Fossil, -c wins over -a.
    if closed {
        state = BranchState::Closed;
    }
    let subcommand = match name {
        "current" if positional.is_empty() => Subcommand::Current,
        "current" => return Err(format!("branch current takes no name\n{USAGE}").into()),
        "info" => Subcommand::Info(positional),
        "new" => match <[String; 2]>::try_from(positional) {
            Ok(_) if shared && private => {
                return Err(format!(
                    "branch new takes --scope shared or --private, not both\n{USAGE}"
                )
                .into());
            }
            Ok([name, basis]) => Subcommand::New {
                name,
                basis,
                shared,
            },
            Err(_) => return Err(format!("branch new takes NAME BASIS\n{USAGE}").into()),
        },
        "close" | "reopen" if positional.is_empty() => {
            return Err(format!("branch {name} takes at least one NAME\n{USAGE}").into());
        }
        "close" | "reopen" => Subcommand::Mark {
            close: name == "close",
            names: positional,
            verbose,
        },
        _ => Subcommand::List {
            state,
            private_only,
            by_time,
            reverse,
            glob: positional.pop(),
        },
    };
    let (repository, checkout) = crate::vcs_open::infer_selection(repository, checkout)?;
    Ok(Some(Options {
        repository,
        checkout,
        subcommand,
        write,
    }))
}

/// Render one line of `branch list`, as Fossil prints it.
/// # Arguments
/// * `name` - The branch.
/// * `private` - True for a private branch.
/// * `current` - True for the branch of the checkout.
/// * `private_only` - True with `-p`, where Fossil prints no `#`.
/// # Returns
/// The line, with its newline.
fn list_line(name: &str, private: bool, current: bool, private_only: bool) -> String {
    let mark = if private && !private_only { "#" } else { " " };
    let star = if current { "* " } else { "  " };
    format!("{mark}{star}{name}\n")
}

/// Render one line of `branch info`, as Fossil prints it.
/// # Arguments
/// * `name` - The name of the command line.
/// * `info` - What the name selects.
/// # Returns
/// The line, with its newline.
fn info_line(name: &str, info: &BranchInfo) -> String {
    match info {
        BranchInfo::Open { date, hash } => {
            format!(
                "{name}: open as of {date} on {}\n",
                &hash[..hash.len().min(16)]
            )
        }
        BranchInfo::NotOpen => format!("{name}: not an open branch\n"),
    }
}

/// Run `branch`.
/// # Arguments
/// * `args` - The arguments after `branch`.
/// # Returns
/// Success after the output.
/// # Errors
/// Gives the refusals of the parser and of the engine, and output failures.
/// # Panics
/// Panics if called from an already running Tokio runtime.
pub(crate) fn run(args: &[OsString]) -> Result<(), Error> {
    let Some(options) = options(args)? else {
        writeln!(std::io::stdout().lock(), "{USAGE}")?;
        return Ok(());
    };
    let (output, warnings) = tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(crate::vcs_open::retry_locked(
            || {
                let options = options.clone();
                async move { run_once(options).await }
            },
            |error: &Error| crate::vcs_open::is_locked(&**error),
        ))?;
    for warning in warnings {
        eprintln!("{warning}");
    }
    std::io::stdout().lock().write_all(output.as_bytes())?;
    Ok(())
}

/// Run one attempt of `branch`.
/// # Arguments
/// * `options` - The parsed command line.
/// # Returns
/// The output and the warnings.
/// # Errors
/// Gives the refusals of the engine.
async fn run_once(options: Options) -> Result<(String, Vec<String>), Error> {
    let limits = crate::vcs_open::limits();
    let mut output = String::new();
    let mut warnings = Vec::new();
    let mut user_note = String::new();
    // The notes of a reopen come after the line of the default user, as in `tag add`.
    let mut notes = String::new();
    let date = crate::date_option::resolve(
        options.write.date.as_deref(),
        options.write.allow_future,
        crate::date_option::clock(),
    )?;
    // Without --date-override, or with `now`, the write transaction takes the date,
    // after the newest check-in or control artifact, so another command never takes it
    // first.
    let clock = options
        .write
        .date
        .as_deref()
        .is_none_or(|date| date == "now")
        .then_some(crate::storage::ClockDate {
            allow_future: options.write.allow_future,
        });
    match &options.subcommand {
        Subcommand::New {
            name,
            basis,
            shared,
        } => {
            let (mut owner, view) = if options.write.dry_run {
                crate::vcs_open::admit_existing_dry(options.repository, options.checkout).await?
            } else {
                crate::vcs_open::admit_existing(options.repository, options.checkout).await?
            };
            // Without --user, the write takes the default user, and says so.
            let (user, source) =
                crate::vcs_user::choose(&mut owner, &view, options.write.user.as_deref()).await?;
            user_note = crate::vcs_user::note(&user, source.as_ref());
            let request = BranchNewRequest {
                expected: &view,
                name,
                basis,
                actor: user.as_bytes(),
                date: date.as_bytes(),
                clock,
                dry_run: options.write.dry_run,
            };
            let outcome = if *shared {
                owner
                    .new_shared_branch(&view.checkout_id, request, limits)
                    .await?
            } else {
                owner
                    .new_private_branch(&view.checkout_id, request, limits)
                    .await?
            };
            // A dry run of a shared branch names what it would publish first.
            if *shared && options.write.dry_run {
                output.push_str(&format!("PUBLISH branch {name}\n"));
            }
            output.push_str(&format!("New branch: {}\n", outcome.hash));
            if options.write.dry_run {
                output.push_str("Dry-run mode: rolling back the new branch.\n");
            }
        }
        Subcommand::Mark {
            close,
            names,
            verbose,
        } => {
            let (mut owner, view) = if options.write.dry_run {
                crate::vcs_open::admit_existing_dry(options.repository, options.checkout).await?
            } else {
                crate::vcs_open::admit_existing(options.repository, options.checkout).await?
            };
            // Without --user, the write takes the default user, and says so.
            let (user, source) =
                crate::vcs_user::choose(&mut owner, &view, options.write.user.as_deref()).await?;
            user_note = crate::vcs_user::note(&user, source.as_ref());
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            let request = BranchMarkRequest {
                expected: &view,
                names: &names,
                close: *close,
                actor: user.as_bytes(),
                date: date.as_bytes(),
                clock,
                dry_run: options.write.dry_run,
            };
            let outcome = owner
                .mark_branches(&view.checkout_id, request, limits)
                .await?;
            warnings = outcome.warnings;
            if *verbose {
                for (name, hash) in &outcome.marked {
                    let verb = if *close { "Closing" } else { "Re-opening" };
                    output.push_str(&format!("{verb} branch [{name}] {hash}\n"));
                }
            }
            if outcome.saved.is_empty() {
                warnings.push("No tags added - nothing to do.".to_owned());
            }
            for ((hash, rid), artifact) in outcome.saved.iter().zip(&outcome.artifacts) {
                if options.write.dry_run && *verbose {
                    output.push_str("Dry-run mode: will roll back new artifact:\n");
                    output.push_str(&String::from_utf8_lossy(artifact));
                }
                output.push_str(&format!("Saved new control artifact {hash} (RID {rid}).\n"));
                if options.write.dry_run {
                    output.push_str("Dry-run mode: rolling back new artifact.\n");
                }
            }
            for (name, hash) in &outcome.unfixed_tags {
                notes.push_str(&crate::vcs_tag::unfixed_note(name, hash));
            }
        }
        Subcommand::List {
            state,
            private_only,
            by_time,
            reverse,
            glob,
        } => {
            let (mut owner, view) =
                crate::vcs_open::admit_existing_read(options.repository, options.checkout).await?;
            let checkout = &view.checkout_id;
            let request = BranchListRequest {
                state: *state,
                private_only: *private_only,
                by_time: *by_time,
                reverse: *reverse,
                glob: glob.as_deref(),
            };
            for branch in owner.branch_list(checkout, request, limits).await? {
                output.push_str(&list_line(
                    &branch.name,
                    branch.private,
                    branch.current,
                    *private_only,
                ));
            }
        }
        Subcommand::Current => {
            let (mut owner, view) =
                crate::vcs_open::admit_existing_read(options.repository, options.checkout).await?;
            let checkout = &view.checkout_id;
            output = format!("{}\n", owner.branch_current(checkout, limits).await?);
        }
        Subcommand::Info(names) => {
            let (mut owner, view) =
                crate::vcs_open::admit_existing_read(options.repository, options.checkout).await?;
            let checkout = &view.checkout_id;
            let found = owner.branch_info(checkout, names, limits).await?;
            for (name, info) in names.iter().zip(&found) {
                output.push_str(&info_line(name, info));
            }
        }
    }
    if !user_note.is_empty() {
        output.push_str(&user_note);
        output.push('\n');
    }
    output.push_str(&notes);
    Ok((output, warnings))
}

#[cfg(test)]
mod tests {
    //! Check the grammar and the lines without a repository.
    use super::*;

    /// Turn string slices into arguments.
    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    /// Parse with the two selectors.
    fn parse(values: &[&str]) -> Result<Option<Options>, Error> {
        let mut all = args(values);
        all.extend(args(&["--repository", "r", "--checkout", "c"]));
        options(&all)
    }

    /// Each subcommand parses its flags, and `branch` alone lists the open branches.
    #[test]
    fn subcommands_parse_their_flags() {
        let list = |values: &[&str]| parse(values).unwrap().unwrap().subcommand;
        let plain = Subcommand::List {
            state: BranchState::Open,
            private_only: false,
            by_time: false,
            reverse: false,
            glob: None,
        };
        assert_eq!(list(&[]), plain);
        assert_eq!(list(&["list"]), plain);
        assert_eq!(list(&["ls"]), plain);
        assert_eq!(
            list(&["list", "-a", "-p", "-t", "-r", "f*"]),
            Subcommand::List {
                state: BranchState::All,
                private_only: true,
                by_time: true,
                reverse: true,
                glob: Some("f*".into()),
            }
        );
        assert!(matches!(
            list(&["ls", "--all"]),
            Subcommand::List {
                state: BranchState::All,
                ..
            }
        ));
        // As in Fossil, -c wins over -a.
        assert!(matches!(
            list(&["ls", "-c", "-a"]),
            Subcommand::List {
                state: BranchState::Closed,
                ..
            }
        ));
        assert!(matches!(
            list(&["ls", "--closed"]),
            Subcommand::List {
                state: BranchState::Closed,
                ..
            }
        ));
        assert_eq!(list(&["current"]), Subcommand::Current);
        assert_eq!(
            list(&["info", "trunk", "private:wip"]),
            Subcommand::Info(vec!["trunk".into(), "private:wip".into()])
        );
        assert_eq!(list(&["info"]), Subcommand::Info(vec![]));
        let parsed = parse(&["current"]).unwrap().unwrap();
        assert_eq!(parsed.repository, PathBuf::from("r"));
        assert_eq!(parsed.checkout, "c");
        for help in ["--help", "-h"] {
            assert!(options(&args(&[help])).unwrap().is_none());
        }
    }

    /// The subcommands that write and the Fossil flags that this build lacks exit 69,
    /// and each other mistake exits 1 with the usage.
    #[test]
    fn refusals_name_what_is_wrong() {
        for name in LATER {
            let error = parse(&[name, "x"]).unwrap_err();
            assert!(crate::storage::unsupported(&*error), "{name}");
            assert!(error.to_string().contains(&format!("branch {name}")));
        }
        for flag in [
            "-m",
            "--merged",
            "-M",
            "--unmerged",
            "--self",
            "--username=me",
            "--users=2",
        ] {
            let error = parse(&["list", flag]).unwrap_err();
            assert!(crate::storage::unsupported(&*error), "{flag}");
        }
        for (values, words) in [
            (&["frob"][..], "should be one of"),
            (&["list", "a", "b"][..], "at most one GLOB"),
            (&["list", "-a", "-a"][..], "duplicate branch option -a"),
            (&["list", "-x"][..], "unknown or duplicate branch option -x"),
            (
                &["current", "-a"][..],
                "unknown or duplicate branch option -a",
            ),
            (&["current", "trunk"][..], "takes no name"),
            (&["info", "--checkout", "d"][..], "unknown or duplicate"),
        ] {
            let error = parse(values).unwrap_err();
            assert!(!crate::storage::unsupported(&*error), "{values:?}");
            assert!(error.to_string().contains(words), "{values:?}: {error}");
        }
        for (values, words) in [
            // Outside a checkout, no locator gives the missing flag.
            (&["list", "--repository", "r"][..], "no checkout holds"),
            (&["list", "--checkout", "c"][..], "no checkout holds"),
            (&["list", "--checkout"][..], "--checkout requires ID"),
            (&["list", "--repository"][..], "--repository requires REPO"),
            (&["list", "--checkout", ""][..], "checkout identity limit"),
        ] {
            let error = options(&args(values)).unwrap_err();
            assert!(error.to_string().contains(words), "{values:?}: {error}");
        }
        use std::os::unix::ffi::OsStringExt;
        for values in [
            vec![OsString::from_vec(vec![0xff])],
            vec![OsString::from("list"), OsString::from_vec(vec![0xff])],
            vec![
                OsString::from("list"),
                OsString::from("--checkout"),
                OsString::from_vec(vec![0xff]),
            ],
        ] {
            assert!(options(&values).unwrap_err().to_string().contains("UTF-8"));
        }
    }

    /// The lines are those of Fossil.
    #[test]
    fn lines_follow_fossil() {
        assert_eq!(list_line("trunk", false, true, false), " * trunk\n");
        assert_eq!(list_line("wip", true, false, false), "#  wip\n");
        assert_eq!(list_line("wip", true, true, true), " * wip\n");
        let open = BranchInfo::Open {
            date: "2026-12-01 09:00:00".into(),
            hash: "0123456789abcdef0123".into(),
        };
        assert_eq!(
            info_line("trunk", &open),
            "trunk: open as of 2026-12-01 09:00:00 on 0123456789abcdef\n"
        );
        assert_eq!(
            info_line("x", &BranchInfo::NotOpen),
            "x: not an open branch\n"
        );
    }
}
