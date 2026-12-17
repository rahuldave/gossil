//! Adapt `gos v tag`, which adds, cancels, lists and finds the tags of check-ins.
//!
//! `add` and `cancel` write one control artifact, as `fossil tag add` and
//! `fossil tag cancel` do. A tag is private unless `add` has `--scope shared`, and a
//! tag on a private check-in is always private. A cancel takes the scope of the tag
//! that it cancels. As in Fossil, `cancel` prints nothing, and so does `add`, apart from
//! the note below. A dry run prints the control artifact. A dry run of a public artifact
//! first prints `PUBLISH tag NAME`.
//!
//! `add` on the open leaf of a branch prints a `NOTE:` while a native compartment exists
//! and any working copy of the SQLite file is in Gossil alone. The note says that a later
//! commit of notes alone or a capture on that leaf changes the notes that the tag reaches.
//!
//! `list` prints each tag name of the repository, or each tag of one check-in with its
//! value, as `fossil tag list` does. `find` prints the check-ins that carry a tag,
//! newest first, in the NDJSON of `gos v timeline`. Each Fossil flag that this build
//! lacks exits 69.
//!
//! ## Recommendations
//! Give a write `--user`, or let it take the default user of [`crate::vcs_user`]. Leave out `--date-override` to take the clock in
//! UTC, or one millisecond after the newest check-in or control artifact when the clock
//! does not pass it. Otherwise give a date later than every check-in and control
//! artifact.
use crate::storage::TagRequest;
use std::{ffi::OsString, io::Write, path::PathBuf};

/// Preserve grammar, admission, storage and output failures.
type Error = Box<dyn std::error::Error>;

/// The grammar of the command.
const USAGE: &str = "Usage: gossil vcs tag add [--repository REPO] [--checkout ID] [--user USER] [--date-override DATE] [--allow-future] [--scope private|shared] [-n|--dry-run] [--] NAME VERSION [VALUE]\n       gossil vcs tag cancel [--repository REPO] [--checkout ID] [--user USER] [--date-override DATE] [--allow-future] [-n|--dry-run] [--] NAME VERSION\n       gossil vcs tag list|ls [--repository REPO] [--checkout ID] [VERSION]\n       gossil vcs tag find [--repository REPO] [--checkout ID] [-n|--limit N] [-t|--type ci] NAME";

/// The flags of each subcommand of `fossil tag` that this build refuses with status 69.
const ADD_REFUSED: &[&str] = &["--propagate", "--raw", "--root", "--user-override"];
/// The flags of `fossil tag cancel` that this build refuses with status 69.
const CANCEL_REFUSED: &[&str] = &["--raw", "--root", "--user-override"];
/// The flags of `fossil tag list` that this build refuses with status 69.
const LIST_REFUSED: &[&str] = &[
    "--raw",
    "--prefix",
    "--tagtype",
    "-t",
    "--values",
    "--sep",
    "-v",
    "--inverse",
    "--root",
];
/// The flags of `fossil tag find` that this build refuses with status 69.
const FIND_REFUSED: &[&str] = &["--raw"];

/// The options that take a value, so that the value is never read as the subcommand.
const VALUED: &[&str] = &[
    "--repository",
    "--checkout",
    "--user",
    "--date-override",
    "--scope",
    "--limit",
    "--type",
];

/// The most check-ins that `find` prints without `--limit`, as in Fossil.
const FIND_LIMIT: usize = 2000;

/// The subcommand and its arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Subcommand {
    /// `add` or `cancel`.
    Write {
        /// True for `cancel`.
        cancel: bool,
        /// The name of the tag.
        name: String,
        /// The version name of the check-in.
        version: String,
        /// The value of `add`.
        value: Option<String>,
        /// True for `--scope shared`.
        shared: bool,
        /// The `--user` of the command line; without it, the default user.
        user: Option<String>,
        /// The date as given, or `None` for the clock.
        date: Option<String>,
        /// `--allow-future`: let a date more than one day after the clock pass. With no
        /// date, let the command take the millisecond after a newest date that is more
        /// than one day after the clock.
        allow_future: bool,
        /// Roll back at the end.
        dry_run: bool,
    },
    /// `list` or `ls`, with an optional version.
    List(Option<String>),
    /// `find`, with the name and the limit.
    Find {
        /// The name of the tag.
        name: String,
        /// The most check-ins.
        limit: usize,
    },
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

/// Refuse a Fossil flag that this build lacks.
/// # Arguments
/// * `name` - The subcommand.
/// * `flag` - The flag.
/// # Returns
/// The refusal with status 69.
fn refuse(name: &str, flag: &str) -> Error {
    let hint = if flag == "--user-override" {
        "; give the user with --user"
    } else if flag == "--propagate" {
        "; Gossil writes no propagating tag"
    } else {
        ""
    };
    Box::new(crate::storage::Unsupported(format!(
        "gossil: tag {name} does not support {flag} in this build{hint}"
    )))
}

/// Give the note of a tag on an open leaf whose notes can still change (CBR-03). A tag
/// names a check-in of the code, and the notes of each compartment follow the paired C of
/// that check-in, so a later commit of notes alone or a capture there changes what the
/// tag gives. `tag add`, `commit --tag` and `branch reopen` print it.
/// # Arguments
/// * `name` - The name of the tag, as given.
/// * `target` - The full hash of the tagged check-in.
/// # Returns
/// The `NOTE:` line, with its end of line.
pub(crate) fn unfixed_note(name: &str, target: &str) -> String {
    let short = target.get(..10).unwrap_or(target);
    format!(
        "NOTE: the tag {name} names the open leaf {short} of its branch, so a later commit of notes alone or a capture there changes the notes that gos v update {name} gives; a point from gos v change link fixes the code and the notes together\n"
    )
}

/// Parse the arguments of `tag`.
/// # Arguments
/// * `args` - The arguments after `tag`.
/// # Returns
/// The options, or `None` for help.
/// # Errors
/// Refuses a Fossil flag that this build lacks, and a type of `find` other than `ci`,
/// as [`crate::storage::Unsupported`]. Also refuses a missing or unknown subcommand,
/// an unknown or repeated option, a wrong count of arguments, a missing value and a
/// value that is not UTF-8.
#[allow(
    clippy::too_many_lines,
    reason = "one parser reads the options of each subcommand of tag"
)]
fn options(args: &[OsString]) -> Result<Option<Options>, Error> {
    if args
        .iter()
        .take_while(|arg| *arg != "--")
        .any(|arg| arg == "--help" || arg == "-h")
    {
        return Ok(None);
    }
    // The subcommand is the first argument that is neither an option nor its value.
    // `-n` and `-t` take a value only in `find`, so before the subcommand they take
    // the next argument as their value unless it names a subcommand. Each argument
    // after `--` is an argument of the subcommand, so a name or a value may start
    // with `-`.
    let mut name = None;
    let mut rest = Vec::new();
    let mut tail: Vec<String> = Vec::new();
    let mut iter = args.iter().peekable();
    while let Some(arg) = iter.next() {
        let text = arg.to_str();
        if arg == "--" {
            for arg in iter.by_ref() {
                let text = arg
                    .to_str()
                    .ok_or("tag arguments must be UTF-8")?
                    .to_owned();
                if name.is_none() {
                    name = Some(text);
                } else {
                    tail.push(text);
                }
            }
            break;
        }
        let short = matches!(text, Some("-n" | "-t"));
        let takes_value = text.is_some_and(|text| VALUED.contains(&text))
            || (short
                && match name.as_deref() {
                    Some(name) => name == "find",
                    None => iter.peek().is_some_and(|next| {
                        !matches!(
                            next.to_str(),
                            Some("add" | "cancel" | "list" | "ls" | "find")
                        )
                    }),
                });
        if takes_value {
            rest.push(arg);
            if let Some(value) = iter.next() {
                rest.push(value);
            }
            continue;
        }
        if name.is_none() && !arg.as_encoded_bytes().starts_with(b"-") {
            name = Some(text.ok_or("tag arguments must be UTF-8")?.to_owned());
            continue;
        }
        rest.push(arg);
    }
    let name =
        name.ok_or_else(|| format!("tag needs a subcommand: add, cancel, find or list\n{USAGE}"))?;
    let name = match name.as_str() {
        "ls" => "list",
        other => other,
    };
    let refused = match name {
        "add" => ADD_REFUSED,
        "cancel" => CANCEL_REFUSED,
        "list" => LIST_REFUSED,
        "find" => FIND_REFUSED,
        _ => {
            return Err(format!(
                "tag subcommand should be one of: add cancel find list ls\n{USAGE}"
            )
            .into());
        }
    };
    let writes = matches!(name, "add" | "cancel");
    let (mut repository, mut checkout) = (None, None);
    let (mut user, mut date) = (None, None);
    let (mut dry_run, mut scope, mut shared) = (false, false, false);
    let mut allow_future = false;
    let (mut limit, mut kind) = (None, false);
    let mut positional = Vec::new();
    let mut args = rest.into_iter();
    while let Some(arg) = args.next() {
        if let Some(flag) = crate::vcs_open::refused_flag(arg, refused) {
            return Err(refuse(name, flag));
        }
        let text = arg.to_str().ok_or("tag arguments must be UTF-8")?;
        let mut value = |what: &str| -> Result<String, Error> {
            let value = args
                .next()
                .ok_or_else(|| format!("{text} requires {what}"))?
                .to_str()
                .ok_or_else(|| format!("{text} must be UTF-8"))?;
            if value.is_empty() || value.contains('\0') {
                return Err(format!("{text} requires {what}").into());
            }
            Ok(value.to_owned())
        };
        match text {
            "--repository" if repository.is_none() => {
                repository = Some(PathBuf::from(value("REPO")?));
            }
            "--checkout" if checkout.is_none() => {
                let id = value("ID")?;
                if id.len() > 1024 {
                    return Err("checkout identity limit or spelling".into());
                }
                checkout = Some(id);
            }
            "--user" if writes && user.is_none() => {
                let actor = value("USER")?;
                if actor.len() > crate::vcs_open::ACTOR_BYTES {
                    return Err("tag user limit".into());
                }
                user = Some(actor);
            }
            "--date-override" if writes && date.is_none() => {
                let text = value("DATE")?;
                if text.len() > 64 {
                    return Err("tag date limit".into());
                }
                crate::date_option::resolve(Some(&text), true, crate::date_option::clock())?;
                date = Some(text);
            }
            "--scope" if name == "add" && !scope => {
                scope = true;
                match value("private or shared")?.as_str() {
                    "private" => (),
                    "shared" => shared = true,
                    _ => return Err("--scope requires private or shared".into()),
                }
            }
            "-n" | "--dry-run" if writes && !dry_run => dry_run = true,
            "--allow-future" if writes && !allow_future => allow_future = true,
            "-n" | "--limit" if name == "find" && limit.is_none() => {
                let text = value("N")?;
                let n: usize = text
                    .parse()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or_else(|| format!("--limit requires a count above 0, not {text:?}"))?;
                limit = Some(n);
            }
            "-t" | "--type" if name == "find" && !kind => {
                kind = true;
                let text = value("TYPE")?;
                if text != "ci" {
                    return Err(Box::new(crate::storage::Unsupported(format!(
                        "gossil: tag find supports only -t ci in this build, not {text:?}"
                    ))));
                }
            }
            _ if !text.starts_with('-') => positional.push(text.to_owned()),
            _ => {
                return Err(format!("unknown or duplicate tag option {text}\n{USAGE}").into());
            }
        }
    }
    positional.extend(tail);
    let subcommand = match name {
        "add" | "cancel" => {
            let cancel = name == "cancel";
            let (tag, version, value) = match (cancel, positional.as_slice()) {
                (false, [tag, version]) | (true, [tag, version]) => (tag, version, None),
                (false, [tag, version, value]) => (tag, version, Some(value.clone())),
                _ if cancel => return Err(format!("tag cancel takes NAME VERSION\n{USAGE}").into()),
                _ => return Err(format!("tag add takes NAME VERSION [VALUE]\n{USAGE}").into()),
            };
            Subcommand::Write {
                cancel,
                name: tag.clone(),
                version: version.clone(),
                value,
                shared,
                user,
                date,
                allow_future,
                dry_run,
            }
        }
        "list" => match <[String; 1]>::try_from(positional) {
            Ok([version]) => Subcommand::List(Some(version)),
            Err(positional) if positional.is_empty() => Subcommand::List(None),
            Err(_) => return Err(format!("tag list takes at most one VERSION\n{USAGE}").into()),
        },
        _ => match <[String; 1]>::try_from(positional) {
            Ok([tag]) => Subcommand::Find {
                name: tag,
                limit: limit.unwrap_or(FIND_LIMIT),
            },
            Err(_) => return Err(format!("tag find takes one NAME\n{USAGE}").into()),
        },
    };
    let (repository, checkout) = crate::vcs_open::infer_selection(repository, checkout)?;
    Ok(Some(Options {
        repository,
        checkout,
        subcommand,
    }))
}

/// Run `tag`.
/// # Arguments
/// * `args` - The arguments after `tag`.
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
                async move { run_once(options).await }
            },
            |error: &Error| crate::vcs_open::is_locked(&**error),
        ))?;
    std::io::stdout().lock().write_all(&output)?;
    Ok(())
}

/// Run one attempt of `tag`.
/// # Arguments
/// * `options` - The parsed command line.
/// # Returns
/// The output.
/// # Errors
/// Gives the refusals of the engine and of the serializer.
async fn run_once(options: Options) -> Result<Vec<u8>, Error> {
    let limits = crate::vcs_open::limits();
    match options.subcommand {
        Subcommand::Write {
            cancel,
            name,
            version,
            value,
            shared,
            user,
            date,
            allow_future,
            dry_run,
        } => {
            // Without --date-override, or with `now`, the write transaction takes the
            // date, after the newest check-in or control artifact.
            let clock = date
                .as_deref()
                .is_none_or(|date| date == "now")
                .then_some(crate::storage::ClockDate { allow_future });
            let date = crate::date_option::resolve(
                date.as_deref(),
                allow_future,
                crate::date_option::clock(),
            )?;
            let (mut owner, view) = if dry_run {
                crate::vcs_open::admit_existing_dry(options.repository, options.checkout).await?
            } else {
                crate::vcs_open::admit_existing(options.repository, options.checkout).await?
            };
            // Without --user, the write takes the default user, and says so.
            let (user, source) =
                crate::vcs_user::choose(&mut owner, &view, user.as_deref()).await?;
            let user_note = crate::vcs_user::note(&user, source.as_ref());
            let request = TagRequest {
                expected: &view,
                name: &name,
                version: &version,
                value: value.as_deref(),
                cancel,
                shared,
                actor: user.as_bytes(),
                date: date.as_bytes(),
                clock,
                dry_run,
            };
            let outcome = owner
                .tag_checkin(&view.checkout_id, request, limits)
                .await?;
            let mut output = Vec::new();
            if dry_run {
                // A dry run of a public artifact names what it would publish first.
                if outcome.shared {
                    let bare = name.strip_prefix("shared:").unwrap_or(&name);
                    output.extend_from_slice(format!("PUBLISH tag {bare}\n").as_bytes());
                }
                output.extend_from_slice(&outcome.artifact);
            }
            if !user_note.is_empty() {
                output.extend_from_slice(format!("{user_note}\n").as_bytes());
            }
            if outcome.unfixed_notes {
                output.extend_from_slice(unfixed_note(&name, &outcome.target).as_bytes());
            }
            Ok(output)
        }
        Subcommand::List(version) => {
            let (mut owner, view) =
                crate::vcs_open::admit_existing_read(options.repository, options.checkout).await?;
            let mut output = String::new();
            match version {
                None => {
                    for name in owner.tag_names(&view.checkout_id, limits).await? {
                        output.push_str(&name);
                        output.push('\n');
                    }
                }
                Some(version) => {
                    for tag in owner.tags_of(&view.checkout_id, &version, limits).await? {
                        match tag.value {
                            Some(value) => output.push_str(&format!("{}={value}\n", tag.name)),
                            None => output.push_str(&format!("{}\n", tag.name)),
                        }
                    }
                }
            }
            Ok(output.into_bytes())
        }
        Subcommand::Find { name, limit } => {
            let (mut owner, view) =
                crate::vcs_open::admit_existing_read(options.repository, options.checkout).await?;
            let rows = owner
                .tag_find(&view.checkout_id, &name, limit, limits)
                .await?;
            let capacity = usize::try_from(limits.content.max_total_decoded_bytes)?;
            crate::vcs_timeline::serialize(&rows, capacity)
        }
    }
}

#[cfg(test)]
mod tests {
    //! Check the grammar of each subcommand and each refusal.
    use super::*;

    /// Turn text into arguments.
    fn os(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    /// The selection that every call gives.
    const BASE: [&str; 4] = ["--repository", "r", "--checkout", "c"];

    /// Parse the base selection with more arguments.
    fn parse(more: &[&str]) -> Result<Option<Options>, Error> {
        let mut values = BASE.to_vec();
        values.extend_from_slice(more);
        options(&os(&values))
    }

    /// The note of an open leaf names the tag, the first 10 hex digits of the check-in,
    /// the update that the notes can change and the point that fixes both.
    #[test]
    fn the_note_of_an_open_leaf_names_the_tag_and_the_check_in() {
        let note = unfixed_note("v2", &"ab".repeat(32));
        assert!(
            note.starts_with("NOTE: the tag v2 names the open leaf ababababab of"),
            "{note}"
        );
        assert!(
            note.contains("the notes that gos v update v2 gives"),
            "{note}"
        );
        assert!(note.contains("gos v change link"), "{note}");
        assert!(note.ends_with('\n') && note.lines().count() == 1, "{note}");
        assert!(unfixed_note("v", "abc").contains("leaf abc of"));
    }

    /// Each subcommand reads its arguments, and the options may come before it.
    #[test]
    fn each_subcommand_reads_its_arguments() {
        let written = parse(&[
            "add",
            "--user",
            "u",
            "--date-override",
            "2026-12-01T09:00:00",
            "--scope",
            "shared",
            "-n",
            "v1",
            "trunk",
            "note",
        ])
        .unwrap()
        .unwrap();
        assert_eq!(
            written.subcommand,
            Subcommand::Write {
                cancel: false,
                name: "v1".into(),
                version: "trunk".into(),
                value: Some("note".into()),
                shared: true,
                user: Some("u".into()),
                date: Some("2026-12-01T09:00:00".into()),
                allow_future: false,
                dry_run: true,
            }
        );
        let cancel = options(&os(&[
            "--user",
            "u",
            "cancel",
            "--repository",
            "r",
            "--checkout",
            "c",
            "--date-override",
            "2026-12-01T09:00:00",
            "v1",
            "tip",
        ]))
        .unwrap()
        .unwrap();
        assert!(matches!(
            cancel.subcommand,
            Subcommand::Write {
                cancel: true,
                shared: false,
                value: None,
                dry_run: false,
                ..
            }
        ));
        assert_eq!(
            parse(&["list"]).unwrap().unwrap().subcommand,
            Subcommand::List(None)
        );
        assert_eq!(
            parse(&["ls", "tip"]).unwrap().unwrap().subcommand,
            Subcommand::List(Some("tip".into()))
        );
        assert_eq!(
            parse(&["find", "-n", "3", "-t", "ci", "v1"])
                .unwrap()
                .unwrap()
                .subcommand,
            Subcommand::Find {
                name: "v1".into(),
                limit: 3
            }
        );
        assert_eq!(
            parse(&["find", "--limit", "7", "--type", "ci", "v1"])
                .unwrap()
                .unwrap()
                .subcommand,
            Subcommand::Find {
                name: "v1".into(),
                limit: 7
            }
        );
        assert_eq!(
            parse(&["find", "v1"]).unwrap().unwrap().subcommand,
            Subcommand::Find {
                name: "v1".into(),
                limit: FIND_LIMIT
            }
        );
        assert!(parse(&["list", "--help"]).unwrap().is_none());
        assert!(options(&os(&["-h"])).unwrap().is_none());
    }

    /// `-n` and `-t` before the subcommand take a value for `find`, and `-n` stays the
    /// dry run of `add` and `cancel`. After `--`, a name or a value may start with `-`.
    #[test]
    fn short_options_and_the_end_of_options() {
        let write = ["--user", "u", "--date-override", "2026-12-01T09:00:00"];
        for args in [
            vec!["-n", "1", "find", "v1"],
            vec!["-t", "ci", "-n", "1", "find", "v1"],
            vec!["--limit", "1", "find", "v1"],
        ] {
            assert_eq!(
                parse(&args).unwrap().unwrap().subcommand,
                Subcommand::Find {
                    name: "v1".into(),
                    limit: 1
                },
                "{args:?}"
            );
        }
        let error = parse(&["-t", "w", "find", "v1"]).unwrap_err();
        assert!(crate::storage::unsupported(&*error), "{error}");
        for sub in ["add", "cancel"] {
            let mut args = vec!["-n", sub];
            args.extend_from_slice(&write);
            args.extend_from_slice(&["v1", "tip"]);
            assert!(
                matches!(
                    parse(&args).unwrap().unwrap().subcommand,
                    Subcommand::Write { dry_run: true, .. }
                ),
                "{args:?}"
            );
        }
        let mut args = vec!["add"];
        args.extend_from_slice(&write);
        args.extend_from_slice(&["-n", "--", "-dash", "tip", "-note"]);
        assert_eq!(
            parse(&args).unwrap().unwrap().subcommand,
            Subcommand::Write {
                cancel: false,
                name: "-dash".into(),
                version: "tip".into(),
                value: Some("-note".into()),
                shared: false,
                user: Some("u".into()),
                date: Some("2026-12-01T09:00:00".into()),
                allow_future: false,
                dry_run: true,
            }
        );
        // The subcommand may follow `--`, and a flag after `--` is an argument.
        let mut args = write.to_vec();
        args.extend_from_slice(&["--", "cancel", "-x", "tip"]);
        assert!(matches!(
            parse(&args).unwrap().unwrap().subcommand,
            Subcommand::Write { cancel: true, ref name, .. } if name == "-x"
        ));
        assert!(parse(&["find", "--", "-h"]).unwrap().is_some());
        assert!(
            parse(&["find", "--", "--raw"]).unwrap().unwrap().subcommand
                == Subcommand::Find {
                    name: "--raw".into(),
                    limit: FIND_LIMIT
                }
        );
    }

    /// Each value of an option must be there, be UTF-8, hold no NUL and fit its ceiling,
    /// and `--scope private` is the default.
    #[test]
    fn option_values_have_limits() {
        use std::os::unix::ffi::OsStringExt;
        let error = |values: Vec<OsString>| options(&values).unwrap_err().to_string();
        assert!(error(os(&["list", "--repository"])).contains("--repository requires REPO"));
        let mut raw = os(&["list", "--repository"]);
        raw.push(OsString::from_vec(b"\xff".to_vec()));
        assert!(error(raw).contains("--repository must be UTF-8"));
        assert!(error(os(&["list", "--repository", ""])).contains("requires REPO"));
        let long = "x".repeat(1025);
        assert!(
            error(os(&["list", "--repository", "r", "--checkout", &long]))
                .contains("checkout identity limit")
        );
        let actor = "u".repeat(crate::vcs_open::ACTOR_BYTES + 1);
        let date = "d".repeat(65);
        let write = |more: &[&str]| {
            let mut values = vec!["add"];
            values.extend_from_slice(more);
            values.extend_from_slice(&["v1", "tip"]);
            parse(&values)
        };
        assert!(
            write(&["--user", &actor, "--date-override", "2026-12-01T09:00:00"])
                .unwrap_err()
                .to_string()
                .contains("tag user limit")
        );
        assert!(
            write(&["--user", "u", "--date-override", &date])
                .unwrap_err()
                .to_string()
                .contains("tag date limit")
        );
        // A missing date takes the clock.
        assert!(matches!(
            write(&["--user", "u"]).unwrap().unwrap().subcommand,
            Subcommand::Write { date: None, .. }
        ));
        // A missing user takes the default user when the command runs.
        assert!(matches!(
            write(&["--date-override", "2026-12-01T09:00:00"])
                .unwrap()
                .unwrap()
                .subcommand,
            Subcommand::Write { user: None, .. }
        ));
        assert!(
            write(&["--user", "u", "--date-override", "yesterday"])
                .unwrap_err()
                .to_string()
                .contains("is not a date that Gossil reads")
        );
        let private = write(&[
            "--user",
            "u",
            "--date-override",
            "2026-12-01T09:00:00",
            "--scope",
            "private",
        ])
        .unwrap()
        .unwrap();
        assert!(matches!(
            private.subcommand,
            Subcommand::Write { shared: false, .. }
        ));
    }

    /// Each Fossil flag that this build lacks exits 69, with its name.
    #[test]
    fn fossil_flags_that_this_build_lacks_are_refused() {
        let write = ["--user", "u", "--date-override", "2026-12-01T09:00:00"];
        let cases: Vec<(Vec<&str>, &str)> = vec![
            (vec!["add", "--propagate", "v1", "tip"], "--propagate"),
            (vec!["add", "--raw", "v1", "tip"], "--raw"),
            (vec!["add", "--root", "v1", "tip"], "--root"),
            (
                vec!["add", "--user-override", "x", "v1", "tip"],
                "--user-override",
            ),
            (vec!["cancel", "--raw", "v1", "tip"], "--raw"),
            (vec!["cancel", "--root", "v1", "tip"], "--root"),
            (
                vec!["cancel", "--user-override=x", "v1", "tip"],
                "--user-override",
            ),
            (vec!["list", "--raw"], "--raw"),
            (vec!["list", "--prefix", "v"], "--prefix"),
            (vec!["list", "--tagtype", "cancel"], "--tagtype"),
            (vec!["list", "-t", "cancel"], "-t"),
            (vec!["list", "--values"], "--values"),
            (vec!["list", "--sep", ","], "--sep"),
            (vec!["list", "-v"], "-v"),
            (vec!["list", "--inverse"], "--inverse"),
            (vec!["ls", "--root", "tip"], "--root"),
            (vec!["find", "--raw", "v1"], "--raw"),
        ];
        for (args, flag) in cases {
            let mut more = if matches!(args[0], "add" | "cancel") {
                write.to_vec()
            } else {
                Vec::new()
            };
            more.extend(args.iter());
            let error = parse(&more).unwrap_err();
            assert!(crate::storage::unsupported(&*error), "{args:?}: {error}");
            assert!(
                error
                    .to_string()
                    .contains(&format!("does not support {flag}")),
                "{error}"
            );
        }
        for kind in ["w", "e", "t", "f", "*"] {
            let error = parse(&["find", "-t", kind, "v1"]).unwrap_err();
            assert!(crate::storage::unsupported(&*error), "{kind}: {error}");
        }
    }

    /// The grammar refuses a missing or unknown subcommand, a wrong count of
    /// arguments, a bad scope or limit, and a repeated option.
    #[test]
    fn the_grammar_refuses_what_it_does_not_read() {
        let write = ["--user", "u", "--date-override", "2026-12-01T09:00:00"];
        let with = |more: &[&str]| {
            let mut values = write.to_vec();
            values.extend_from_slice(more);
            parse(&values).unwrap_err().to_string()
        };
        assert!(
            parse(&[])
                .unwrap_err()
                .to_string()
                .contains("needs a subcommand")
        );
        assert!(
            parse(&["branch"])
                .unwrap_err()
                .to_string()
                .contains("should be one of")
        );
        assert!(with(&["add", "v1"]).contains("takes NAME VERSION [VALUE]"));
        assert!(with(&["add", "v1", "a", "b", "c"]).contains("takes NAME VERSION [VALUE]"));
        assert!(with(&["cancel", "v1", "a", "b"]).contains("takes NAME VERSION"));
        // A missing user takes the default user when the command runs.
        assert!(parse(&["add", "v1", "tip"]).is_ok());
        assert!(with(&["add", "--scope", "public", "v1", "tip"]).contains("private or shared"));
        assert!(
            with(&["cancel", "--scope", "shared", "v1", "tip"]).contains("unknown or duplicate")
        );
        assert!(with(&["add", "-n", "-n", "v1", "tip"]).contains("unknown or duplicate"));
        assert!(
            parse(&["list", "a", "b"])
                .unwrap_err()
                .to_string()
                .contains("at most one VERSION")
        );
        assert!(
            parse(&["find"])
                .unwrap_err()
                .to_string()
                .contains("one NAME")
        );
        assert!(
            parse(&["find", "-n", "0", "v1"])
                .unwrap_err()
                .to_string()
                .contains("above 0")
        );
        assert!(
            parse(&["find", "-n", "x", "v1"])
                .unwrap_err()
                .to_string()
                .contains("above 0")
        );
        assert!(
            parse(&["list", "--user", "u"])
                .unwrap_err()
                .to_string()
                .contains("unknown or duplicate")
        );
        assert!(
            options(&os(&["list", "--checkout", "c"]))
                .unwrap_err()
                .to_string()
                .contains("--repository")
        );
        assert!(
            options(&os(&["list", "--repository", "r"]))
                .unwrap_err()
                .to_string()
                .contains("--checkout")
        );
        assert!(
            parse(&["list", "--repository"])
                .unwrap_err()
                .to_string()
                .contains("unknown or duplicate")
        );
        let mut empty = BASE.to_vec();
        empty.extend(["list", "--checkout"]);
        assert!(options(&os(&empty)).is_err());
    }
}
