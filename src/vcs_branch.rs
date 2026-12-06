//! Adapt `branch list`, `branch current` and `branch info`, which read the branches of
//! a repository and change nothing.
//!
//! Each subcommand takes explicit repository and checkout selections, as the other
//! `vcs` commands do, and prints the lines of `fossil branch`. With no subcommand,
//! `branch` lists the open branches, as Fossil does. `list` marks the branch of the
//! checkout with `*` and a private branch with `#`. The subcommands that write, `new`,
//! `close` and `reopen`, and the subcommands `hide`, `unhide` and `lsh` exit 69, as does
//! a Fossil flag that this build lacks.
//!
//! ## Recommendations
//! Keep the output lines of Fossil, so that a person who knows Fossil reads them.
use crate::storage::{BranchInfo, BranchListRequest, BranchState};
use std::{ffi::OsString, io::Write, path::PathBuf};

/// Preserve grammar, admission, storage and output failures.
type Error = Box<dyn std::error::Error>;

/// The grammar of the command.
const USAGE: &str = "Usage: gossil vcs branch list|ls --repository REPO --checkout ID [-a|--all] [-c|--closed] [-p] [-r] [-t] [GLOB]\n       gossil vcs branch current --repository REPO --checkout ID\n       gossil vcs branch info --repository REPO --checkout ID NAME ...";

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

/// The subcommands of `fossil branch` that this build refuses with status 69.
const LATER: &[&str] = &["new", "close", "reopen", "hide", "unhide", "lsh"];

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
}

/// Parse the arguments of `branch`.
/// # Arguments
/// * `args` - The arguments after `branch`.
/// # Returns
/// The options, or `None` for help.
/// # Errors
/// Refuses a subcommand or a Fossil flag that this build lacks (as
/// [`crate::storage::Unsupported`]), an unknown subcommand, an unknown or repeated
/// option, a second pattern, a missing value and a value that is not UTF-8.
fn options(args: &[OsString]) -> Result<Option<Options>, Error> {
    if matches!(args, [arg] if arg == "--help" || arg == "-h") {
        return Ok(None);
    }
    let (name, rest) = match args.split_first() {
        Some((first, rest)) if !first.as_encoded_bytes().starts_with(b"-") => (
            first.to_str().ok_or("branch arguments must be UTF-8")?,
            rest,
        ),
        _ => ("list", args),
    };
    if LATER.contains(&name) {
        return Err(Box::new(crate::storage::Unsupported(format!(
            "gossil: branch {name} is not supported in this build"
        ))));
    }
    let list = matches!(name, "list" | "ls");
    if !list && name != "current" && name != "info" {
        return Err(
            format!("branch subcommand should be one of: current info list ls\n{USAGE}").into(),
        );
    }
    let (mut repository, mut checkout) = (None, None);
    let mut state = BranchState::Open;
    let (mut all, mut closed, mut private_only, mut by_time, mut reverse) =
        (false, false, false, false, false);
    let mut positional = Vec::new();
    let mut args = rest.iter();
    while let Some(arg) = args.next() {
        if list && let Some(flag) = crate::vcs_open::refused_flag(arg, REFUSED) {
            return Err(Box::new(crate::storage::Unsupported(format!(
                "gossil: branch list does not support {flag} in this build"
            ))));
        }
        let text = arg.to_str().ok_or("branch arguments must be UTF-8")?;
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
            "-a" | "--all" if list => {
                once(&mut all)?;
                state = BranchState::All;
            }
            "-c" | "--closed" if list => once(&mut closed)?,
            "-p" if list => once(&mut private_only)?,
            "-t" if list => once(&mut by_time)?,
            "-r" if list => once(&mut reverse)?,
            _ if !text.starts_with('-') && (name == "info" || positional.is_empty()) => {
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
        _ => Subcommand::List {
            state,
            private_only,
            by_time,
            reverse,
            glob: positional.pop(),
        },
    };
    Ok(Some(Options {
        repository: repository.ok_or("branch requires --repository REPO")?,
        checkout: checkout.ok_or("branch requires --checkout ID")?,
        subcommand,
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
    let output = tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(crate::vcs_open::retry_locked(
            || {
                let options = options.clone();
                async move {
                    let (mut owner, view) =
                        crate::vcs_open::admit_existing_read(options.repository, options.checkout)
                            .await?;
                    let limits = crate::vcs_open::limits();
                    let checkout = &view.checkout_id;
                    let mut output = String::new();
                    match &options.subcommand {
                        Subcommand::List {
                            state,
                            private_only,
                            by_time,
                            reverse,
                            glob,
                        } => {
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
                            output = format!("{}\n", owner.branch_current(checkout, limits).await?);
                        }
                        Subcommand::Info(names) => {
                            let found = owner.branch_info(checkout, names, limits).await?;
                            for (name, info) in names.iter().zip(&found) {
                                output.push_str(&info_line(name, info));
                            }
                        }
                    }
                    Ok::<String, Error>(output)
                }
            },
            |error: &Error| crate::vcs_open::is_locked(&**error),
        ))?;
    std::io::stdout().lock().write_all(output.as_bytes())?;
    Ok(())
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
            (
                &["list", "--repository", "r"][..],
                "branch requires --checkout ID",
            ),
            (
                &["list", "--checkout", "c"][..],
                "branch requires --repository REPO",
            ),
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
