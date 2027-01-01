//! `gos v land BRANCH`: copy the tree of the tip of a private branch onto `trunk`.
//!
//! The land finds the SQLite file and the working copy where it runs from the locator of
//! the current folder, as a commit does. It writes one public check-in L on `trunk`, whose
//! one parent is the tip of `trunk` and whose tree is the tree of the tip of BRANCH. The
//! check-ins of BRANCH stay private. No working copy moves, so `gos v update trunk` takes a
//! working copy to L.
//!
//! The comment, the user and the date follow the rules of `gos v commit`. The land needs
//! `-m`/`--comment` or `-M`/`--message-file`. It takes the default user without `--user`,
//! and the clock in the write transaction without `--date-override`. `-n`/`--dry-run` runs the land, rolls it back,
//! and prints the `PUBLISH` line of each path whose bytes L would make public.
//!
//! The land also brings the notes of the branch to `trunk`. When the notes of a compartment
//! differ between the tip of BRANCH and the tip of `trunk`, it writes one private check-in
//! C that names L. It prints the line of that C as a commit does. A land that
//! would drop a change of the notes of `trunk` exits 1 and writes nothing.
//!
//! ## Recommendations
//! Run a land with `--dry-run` first, because a public check-in cannot be taken back.
use std::ffi::OsString;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;

/// Preserve adapter, storage and output failures through one private result type.
type Error = Box<dyn std::error::Error>;

/// The usage line of `vcs land`.
pub(crate) const USAGE: &str = "Usage: gossil vcs land [--repository REPO] [--checkout ID] [--user USER] -m|--comment TEXT|-M|--message-file FILE [--date-override DATE] [--allow-future] [-n|--dry-run] BRANCH";

/// The parsed command line.
#[derive(Clone, Debug, Default)]
struct Options {
    /// The name of the private branch.
    branch: String,
    /// The SQLite file, from `--repository` or the locator.
    repository: PathBuf,
    /// The working copy, from `--checkout` or the locator.
    checkout: String,
    /// The user of `--user`, or `None` for the default user.
    user: Option<String>,
    /// The comment of L.
    comment: Arc<String>,
    /// The date as given: absent, or `now`, for the clock.
    date: Option<String>,
    /// `--allow-future`.
    allow_future: bool,
    /// `-n`/`--dry-run`.
    dry_run: bool,
}

/// Refuse an option that land does not take, or that it gives twice.
/// # Arguments
/// * `arg` - The option.
/// # Returns
/// The refusal, which ends with the usage line.
fn unknown(arg: &str) -> Error {
    format!("land does not know the option {arg}, or it is given twice\n{USAGE}").into()
}

/// Parse the arguments of `land`.
/// # Arguments
/// * `args` - The arguments after `land`.
/// * `comment_bytes` - The largest comment, in bytes.
/// * `stdin` - Where `--message-file -` reads the comment.
/// # Returns
/// The options.
/// # Errors
/// Refuses an unknown or repeated option, a missing value, a value that is not UTF-8 or
/// holds NUL, a missing or second BRANCH, a missing, empty or too large comment, both
/// `--comment` and `--message-file`, an unreadable message file, and a date that Gossil
/// does not read.
fn options(
    args: &[OsString],
    comment_bytes: usize,
    stdin: &mut dyn std::io::Read,
) -> Result<Options, Error> {
    let mut options = Options::default();
    let (mut branch, mut comment) = (None::<String>, None::<Arc<String>>);
    let (mut repository, mut checkout) = (None::<PathBuf>, None::<String>);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let text = arg.to_str().ok_or("land arguments must be UTF-8")?;
        if !text.starts_with('-') {
            if branch.is_some() {
                return Err(format!("land takes one BRANCH\n{USAGE}").into());
            }
            branch = Some(text.to_owned());
            continue;
        }
        match text {
            "--allow-future" if !options.allow_future => {
                options.allow_future = true;
                continue;
            }
            "-n" | "--dry-run" if !options.dry_run => {
                options.dry_run = true;
                continue;
            }
            "-m" | "--comment" | "-M" | "--message-file" | "--user" | "--date-override"
            | "--repository" | "--checkout" => {}
            _ => return Err(unknown(text)),
        }
        let value = args.next().ok_or(format!("{text} requires a value"))?;
        if matches!(text, "-M" | "--message-file") {
            if comment.is_some() {
                return Err("land takes --comment or --message-file, not both".into());
            }
            comment = Some(crate::vcs_recording::message_file(
                value,
                comment_bytes,
                stdin,
            )?);
            continue;
        }
        let value = value
            .to_str()
            .ok_or(format!("the value of {text} must be UTF-8"))?;
        if value.contains('\0') {
            return Err(format!("the value of {text} contains NUL").into());
        }
        match text {
            "-m" | "--comment" => {
                if comment.is_some() {
                    return Err("land takes --comment or --message-file, not both".into());
                }
                if value.is_empty() {
                    return Err(
                        "the comment is empty, and a land needs a comment: give -m TEXT, or -M FILE"
                            .into(),
                    );
                }
                if value.len() > comment_bytes {
                    return Err(format!(
                        "the comment has more than the {comment_bytes} bytes that one comment may have; give a shorter comment, or put it in a file and give -M FILE"
                    )
                    .into());
                }
                comment = Some(Arc::new(value.to_owned()));
            }
            "--user" if options.user.is_none() => {
                if value.is_empty() || value.len() > crate::vcs_open::ACTOR_BYTES {
                    return Err("land user limit".into());
                }
                options.user = Some(value.to_owned());
            }
            "--date-override" if options.date.is_none() => {
                if value.is_empty() || value.len() > 64 {
                    return Err("land date limit".into());
                }
                crate::date_option::resolve(Some(value), true, crate::date_option::clock())?;
                options.date = Some(value.to_owned());
            }
            "--repository" if repository.is_none() => repository = Some(PathBuf::from(value)),
            "--checkout" if checkout.is_none() => checkout = Some(value.to_owned()),
            _ => return Err(unknown(text)),
        }
    }
    options.branch = branch.ok_or(format!("land requires BRANCH\n{USAGE}"))?;
    options.comment = comment
        .ok_or("land requires a comment: give -m|--comment TEXT or -M|--message-file FILE")?;
    (options.repository, options.checkout) =
        crate::vcs_open::infer_selection(repository, checkout)?;
    Ok(options)
}

/// Give the lines of a land that recorded L.
/// # Arguments
/// * `outcome` - What the land wrote.
/// * `branch` - The name of the branch.
/// # Returns
/// The lines, without a last newline.
fn landed_lines(outcome: &crate::storage::LandOutcome, branch: &str) -> String {
    format!(
        "Recorded shared check-in: {}\nLanded the tree of the private branch {branch} at {} on trunk, after {}; the check-ins of {branch} stay private\nNo working copy moved; gos v update trunk takes a working copy to the new check-in",
        outcome.hash, outcome.tip, outcome.parent
    )
}

/// Run one land.
/// # Arguments
/// * `args` - The arguments after `land`.
/// # Returns
/// Success after the result is written to standard output.
/// # Errors
/// Gives the refusals of the parse, of the admission and of the land. A dry run refuses a
/// working copy with an interrupted update, and does not finish that update. A failure of
/// the output after the commit cannot undo the commit.
/// # Panics
/// Panics if called from an already running Tokio runtime.
pub(crate) fn run(args: &[OsString]) -> Result<(), Error> {
    let options = options(
        args,
        crate::vcs_recording::COMMENT_BYTES,
        &mut std::io::stdin().lock(),
    )?;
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
            let (mut owner, view) = if options.dry_run {
                crate::vcs_open::admit_existing_dry(options.repository, options.checkout).await?
            } else {
                crate::vcs_open::admit_existing(options.repository, options.checkout).await?
            };
            let (actor, source) =
                crate::vcs_user::choose(&mut owner, &view, options.user.as_deref()).await?;
            let user_note = crate::vcs_user::note(&actor, source.as_ref());
            let outcome = owner
                .land_branch(
                    &view.checkout_id,
                    crate::storage::LandRequest {
                        expected: &view,
                        branch: &options.branch,
                        actor: actor.as_bytes(),
                        comment: options.comment.as_bytes(),
                        date: date.as_bytes(),
                        clock,
                        dry_run: options.dry_run,
                        tracking: crate::vcs_open::tracking_limits(),
                    },
                    crate::vcs_open::limits(),
                )
                .await?;
            let mut message = if options.dry_run {
                crate::vcs_recording::dry_run_report(
                    (true, None, &[]),
                    &outcome.hash,
                    &outcome.published,
                    &options.comment,
                    "land",
                )?
            } else {
                landed_lines(&outcome, &options.branch)
            };
            for line in crate::vcs_recording::compartment_lines(
                &outcome.compartments,
                options.dry_run,
                "land",
            ) {
                message.push('\n');
                message.push_str(&line);
            }
            if !user_note.is_empty() {
                message.push('\n');
                message.push_str(&user_note);
            }
            Ok::<_, Error>(message)
        }
    };
    let message = tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(crate::vcs_open::retry_locked(attempt, |error: &Error| {
            crate::vcs_open::is_locked(&**error)
        }))?;
    writeln!(std::io::stdout().lock(), "{message}")?;
    Ok(())
}

#[cfg(test)]
/// Check the grammar of `land`.
mod tests {
    use super::*;

    /// Parse with a small comment ceiling and the given standard input.
    /// # Arguments
    /// * `values` - The arguments after `land`.
    /// # Returns
    /// The options, or the refusal as text.
    fn parse(values: &[&str]) -> Result<Options, String> {
        let args: Vec<OsString> = values.iter().map(OsString::from).collect();
        options(&args, 8, &mut &b"from stdin"[..]).map_err(|error| error.to_string())
    }

    #[test]
    fn the_grammar_takes_one_branch_and_one_comment() {
        let parsed = parse(&[
            "feat",
            "-m",
            "land",
            "--user",
            "ann",
            "--date-override",
            "2026-12-01T00:00:00",
            "--allow-future",
            "-n",
            "--repository",
            "/r",
            "--checkout",
            "w",
        ])
        .unwrap();
        assert_eq!(parsed.branch, "feat");
        assert_eq!(parsed.comment.as_str(), "land");
        assert_eq!(parsed.user.as_deref(), Some("ann"));
        assert_eq!(parsed.date.as_deref(), Some("2026-12-01T00:00:00"));
        assert!(parsed.allow_future && parsed.dry_run);
        assert_eq!(
            (parsed.repository, parsed.checkout),
            (PathBuf::from("/r"), "w".to_owned())
        );
        // -M - reads the comment from standard input, up to the ceiling.
        let error =
            parse(&["feat", "-M", "-", "--repository", "/r", "--checkout", "w"]).unwrap_err();
        assert!(error.contains("more than the 8 bytes"), "{error}");
    }

    #[test]
    fn the_grammar_names_each_refusal() {
        let cases: &[(&[&str], &str)] = &[
            (&["-m", "x"], "land requires BRANCH"),
            (&["a", "b", "-m", "x"], "land takes one BRANCH"),
            (&["a"], "land requires a comment"),
            (&["a", "-m", ""], "the comment is empty"),
            (&["a", "-m", "123456789"], "more than the 8 bytes"),
            (&["a", "-m", "x", "-m", "y"], "not both"),
            (&["a", "-m", "x", "-M", "-"], "not both"),
            (
                &["a", "--scope", "shared"],
                "does not know the option --scope",
            ),
            (&["a", "-n", "-n"], "does not know the option -n"),
            (
                &["a", "--user", "a", "--user", "b"],
                "does not know the option --user",
            ),
            (&["a", "--user", ""], "land user limit"),
            (&["a", "--date-override", ""], "land date limit"),
            (&["a", "--date-override", "yesterday"], "date"),
            (&["a", "-m"], "-m requires a value"),
            (&["a", "-m", "x\0"], "contains NUL"),
        ];
        for (args, words) in cases {
            let error = parse(args).unwrap_err();
            assert!(error.contains(words), "{args:?}: {error}");
        }
        let args = [OsString::from("a"), {
            use std::os::unix::ffi::OsStringExt;
            OsString::from_vec(vec![0xff])
        }];
        let error = options(&args, 8, &mut &b""[..]).unwrap_err().to_string();
        assert!(error.contains("must be UTF-8"), "{error}");
        let args = [OsString::from("a"), OsString::from("-m"), {
            use std::os::unix::ffi::OsStringExt;
            OsString::from_vec(vec![0xff])
        }];
        let error = options(&args, 8, &mut &b""[..]).unwrap_err().to_string();
        assert!(error.contains("must be UTF-8"), "{error}");
    }

    #[test]
    fn the_lines_name_l_the_tip_and_the_parent() {
        let outcome = crate::storage::LandOutcome {
            hash: "l".to_owned(),
            tip: "t".to_owned(),
            parent: "p".to_owned(),
            published: Vec::new(),
            compartments: Vec::new(),
        };
        assert_eq!(
            landed_lines(&outcome, "feat"),
            "Recorded shared check-in: l\nLanded the tree of the private branch feat at t on trunk, after p; the check-ins of feat stay private\nNo working copy moved; gos v update trunk takes a working copy to the new check-in"
        );
    }
}
