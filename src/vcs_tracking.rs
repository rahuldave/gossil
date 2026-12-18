//! Adapt native add, rm and tracked status to bounded explicit commands.
//!
//! ## Recommendations
//! Run `vcs open` to establish or recover the locator first. Add explicit regular
//! files, or every file under a directory as `fossil add DIR` does, stop tracking
//! files with `rm`, and inspect recorded, edited, pending, removed and missing paths.
use crate::storage::TrackingLimits;
use crate::vcs_open::tracking_limits as limits;
use std::{ffi::OsString, path::PathBuf};
/// Preserve storage, locator and I/O causes through the command boundary.
type Error = Box<dyn std::error::Error>;
/// Head the status table, and give the meaning of each state letter.
const HEADING: &str =
    "Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):";
/// Name the tracking command that the product entry dispatched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verb {
    /// `add`: track the named files, and every file under each named directory.
    Add,
    /// `rm`, also named `forget`: stop tracking explicit files, and leave them on disk.
    Remove,
    /// `status`: list the tracked files.
    Status,
}
impl Verb {
    /// Give the canonical name of the command, for its messages.
    /// # Returns
    /// `add`, `rm` or `status`.
    fn name(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Remove => "rm",
            Self::Status => "status",
        }
    }
}
/// Explicit selections and bounded UTF-8 relative paths.
#[derive(Clone)]
struct Options {
    /// The repository, from `--repository` or the locator of the checkout.
    repository: PathBuf,
    /// The checkout, from `--checkout` or the locator of the checkout.
    checkout: String,
    /// The paths from the root of the checkout, within finite ceilings.
    paths: Vec<String>,
    /// The options of a directory walk, which only `add` takes.
    walk: crate::storage::AddOptions,
    /// Read and hash every file, which only `status` takes, as `fossil status --hash`.
    hash: bool,
    /// The value of `--compartment`, which only `status` takes, or `None` for the code
    /// and every compartment.
    compartment: Option<String>,
}
/// Parse exact long options; reject unsupported status paths and ambiguous selections.
/// # Arguments
/// * `args` - Command suffix after the selected add, rm or status verb.
/// * `verb` - The command. `add` and `rm` require repeated path options, and `status` refuses them.
/// * `limits` - The path ceilings.
/// # Returns
/// Explicit selectors with bounded owned path strings.
/// # Errors
/// Refuses unknown/duplicate selectors, missing values, non-UTF-8 identities/paths and bounds.
fn options(args: &[OsString], verb: Verb, limits: TrackingLimits) -> Result<Options, Error> {
    let add = verb != Verb::Status;
    let mut repository = None;
    let mut checkout = None;
    let mut paths = Vec::new();
    let mut walk = crate::storage::AddOptions::default();
    let mut dotfiles = false;
    let mut hash = false;
    let mut compartment = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        // `--hash` alone takes no value, as in `fossil status`.
        if arg == "--hash" && verb == Verb::Status && !hash {
            hash = true;
            continue;
        }
        if verb == Verb::Status
            && let Some(name) =
                crate::vcs_open::compartment_option("status", arg, &mut args, compartment.is_some())
        {
            compartment = Some(name?);
            continue;
        }
        // `--dotfiles` alone takes no value, as in `fossil add`.
        if arg == "--dotfiles" && verb == Verb::Add && !dotfiles {
            dotfiles = true;
            walk.dotfiles = true;
            continue;
        }
        let valued = matches!(arg.to_str(), Some("--repository" | "--checkout"))
            || (add && arg == "--path")
            || (verb == Verb::Add && (arg == "--ignore" || arg == "--clean"));
        if !valued {
            return Err(unknown_option(verb, arg).into());
        }
        let value = args
            .next()
            .ok_or_else(|| format!("{} requires a value", arg.to_string_lossy()))?;
        let list = |value: &OsString| -> Result<String, Error> {
            let text = value
                .to_str()
                .ok_or("an ignore pattern list must be UTF-8")?;
            if text.len() > 1 << 20 {
                return Err("an ignore pattern list has more than 1048576 bytes".into());
            }
            Ok(text.to_owned())
        };
        if arg == "--ignore" && verb == Verb::Add && walk.ignore.is_none() {
            walk.ignore = Some(list(value)?);
        } else if arg == "--clean" && verb == Verb::Add && walk.clean.is_none() {
            walk.clean = Some(list(value)?);
        } else if arg == "--repository" && repository.is_none() {
            repository = Some(PathBuf::from(value));
        } else if arg == "--checkout" && checkout.is_none() {
            let text = value.to_str().ok_or("checkout ID must be UTF-8")?;
            if text.is_empty() || text.len() > 1024 || text.contains('\0') {
                return Err("checkout identity limit or spelling".into());
            }
            checkout = Some(text.to_owned());
        } else if arg == "--path" && add {
            let text = value.to_str().ok_or("tracking path must be UTF-8")?;
            if text.len() > limits.path_bytes {
                return Err("tracking path limit".into());
            }
            if paths.len() >= limits.paths {
                return Err(too_many_paths(verb.name(), limits.paths).into());
            }
            paths.push(text.to_owned());
        } else {
            return Err(format!(
                "{} {} is given twice\n{}",
                verb.name(),
                arg.to_string_lossy(),
                usage(verb)
            )
            .into());
        }
    }
    if add && paths.is_empty() {
        return Err(format!("{} requires at least one --path PATH", verb.name()).into());
    }
    let (repository, checkout) = crate::vcs_open::infer_selection(repository, checkout)?;
    Ok(Options {
        repository,
        checkout,
        // Each path is relative to the current folder, as in Fossil and Git.
        paths: crate::vcs_open::tree_paths(paths)?,
        walk,
        hash,
        compartment,
    })
}
/// Give the usage line of a command.
/// # Arguments
/// * `verb` - The command.
/// # Returns
/// The usage line.
fn usage(verb: Verb) -> &'static str {
    match verb {
        Verb::Add => {
            "Usage: gos v add [--repository REPO] [--checkout ID] --path PATH [--path PATH ...] [--dotfiles] [--ignore CSG] [--clean CSG]"
        }
        Verb::Remove => {
            "Usage: gos v rm [--repository REPO] [--checkout ID] --path PATH [--path PATH ...]"
        }
        Verb::Status => {
            "Usage: gos v status [--repository REPO] [--checkout ID] [--hash] [--compartment NAME]"
        }
    }
}

/// Refuse an argument that the command does not take, and say what it takes.
/// # Arguments
/// * `verb` - The command.
/// * `arg` - The argument.
/// # Returns
/// The refusal. For a positional file of add or rm it names `--path`, and for an
/// unknown option it names the option. Each refusal ends with the usage line.
fn unknown_option(verb: Verb, arg: &std::ffi::OsStr) -> String {
    let shown = arg.to_string_lossy();
    if !arg.as_encoded_bytes().starts_with(b"-") {
        return match verb {
            Verb::Status => format!(
                "status takes no file, but was given {shown:?}\n{}",
                usage(verb)
            ),
            _ => format!(
                "{} takes each file with --path, as in --path {shown:?}\n{}",
                verb.name(),
                usage(verb)
            ),
        };
    }
    format!(
        "{} does not know the option {shown}\n{}",
        verb.name(),
        usage(verb)
    )
}

/// Refuse a command that names more paths than one command may name.
/// # Arguments
/// * `command` - The verb, such as `add`.
/// * `ceiling` - The most paths that one command names.
/// # Returns
/// The plain refusal.
pub(crate) fn too_many_paths(command: &str, ceiling: usize) -> String {
    format!("{command} names more than the {ceiling} paths that one command may name")
}

/// Run the write of add or rm in its own transaction. Status writes nothing.
/// # Arguments
/// * `owner` - The open repository.
/// * `view` - The admitted checkout view.
/// * `verb` - The command.
/// * `options` - The parsed paths and walk options.
/// # Returns
/// The warnings that add prints, such as each skipped file and each large file, and
/// whether add held back a new top-level path.
/// # Errors
/// Propagates the refusal of the write.
async fn write(
    owner: &mut crate::storage::LocalOwnerRepository,
    view: &crate::storage::CheckoutView,
    verb: Verb,
    options: &Options,
) -> Result<(Vec<String>, bool), Error> {
    let mut warnings = Vec::new();
    let mut held = false;
    let paths: Vec<&str> = options.paths.iter().map(String::as_str).collect();
    if verb == Verb::Remove {
        owner
            .remove_files(
                &view.checkout_id,
                &paths,
                view,
                crate::vcs_open::limits(),
                limits(),
            )
            .await?;
    }
    if verb == Verb::Add {
        let outcome = owner
            .add_paths(
                &view.checkout_id,
                &paths,
                &options.walk,
                view,
                crate::vcs_open::limits(),
                limits(),
            )
            .await?;
        // Fossil prints SKIP for a file that it leaves out; Gossil says why.
        for skipped in &outcome.skipped {
            warnings.push(format!(
                "add skipped {:?}: {}",
                skipped.path, skipped.reason
            ));
        }
        // Each new path that a compartment claims, which the walk left out of every
        // branch.
        for claimed in &outcome.claimed {
            warnings.push(claimed_line(claimed));
        }
        // Each new top-level path that the walk of `.` held back on a shared branch, with
        // the command to share it and the pattern that keeps it out.
        let below = crate::vcs_open::below_root(&view.registered_root);
        for path in &outcome.held {
            warnings.push(held_line(path, &outcome.branch, &below));
        }
        held = !outcome.held.is_empty();
        // A named file warns even when it is already tracked, and a walk warns
        // for each file that it added.
        let read: std::collections::BTreeSet<&str> = paths
            .iter()
            .copied()
            .chain(outcome.added.iter().map(String::as_str))
            .collect();
        let read: Vec<&str> = read.into_iter().collect();
        warnings.extend(crate::vcs_open::large_file_warnings(
            &view.registered_root,
            &read,
        ));
    }
    Ok((warnings, held))
}

/// The exit status of an add that held back a new top-level path of `.` on a shared
/// branch. It added the other paths.
pub(crate) const HELD_STATUS: u8 = 3;

/// Give the line of add for a new path that a walk left out because a compartment
/// claims it.
/// # Arguments
/// * `path` - The claimed path.
/// # Returns
/// The line, which names the path, the compartment and its pattern, and what to do.
fn claimed_line(path: &crate::storage::ClaimedPath) -> String {
    let claim = crate::compartment_paths::Claim {
        compartment: path.compartment.as_deref(),
        id: None,
        pattern: &path.pattern,
    };
    format!(
        "add skipped {:?}: {}. {}",
        path.path,
        crate::storage::claim_owner_words(claim),
        crate::storage::claim_next_words(claim)
    )
}

/// Give the line of add for a new top-level path that the walk of `.` held back.
/// # Arguments
/// * `path` - The held folder or working file.
/// * `branch` - The shared branch of the working copy.
/// * `below` - The folders from the root down to the current folder.
/// # Returns
/// The line, which names the path, the rule, the command that shares it and the
/// commands that give the pattern to a compartment, which keeps it out of every code
/// branch.
fn held_line(path: &crate::storage::HeldPath, branch: &str, below: &[String]) -> String {
    let name = &path.name;
    let (kind, pattern) = if path.folder {
        ("folder", format!("{}/*", glob_literal(name)))
    } else {
        ("working file", glob_literal(name))
    };
    format!(
        "add held back the new top-level {kind} {name:?}: on the shared branch {branch}, the walk of the root folder adds new working files only below the top-level folders that the working copy tracks. To share it, run gos v add --path {0}. To keep it private, give its pattern to a compartment: gos v compartment edit NAME --add-path {1}, or gos v compartment new NAME --path {1}",
        // `--path` is read from the current folder, so the share command names the
        // path from there, as status does. The pattern stays from the root.
        shell_quote(&crate::vcs_open::from_here(name, below)),
        shell_quote(&pattern)
    )
}

/// Write a name as a Fossil glob pattern that matches only that name.
///
/// `sqlite3_strglob`, which [`crate::glob`] uses, reads `*`, `?` and `[` as wildcards,
/// so each is put in a class of its own, such as `[*]` or `[[]`.
/// # Arguments
/// * `name` - The literal name.
/// # Returns
/// The pattern.
pub(crate) fn glob_literal(name: &str) -> String {
    let mut pattern = String::with_capacity(name.len());
    for character in name.chars() {
        if matches!(character, '*' | '?' | '[') {
            pattern.push('[');
            pattern.push(character);
            pattern.push(']');
        } else {
            pattern.push(character);
        }
    }
    pattern
}

/// Quote a word for a POSIX shell, in single quotes, with `'\''` for each `'`.
/// # Arguments
/// * `word` - The word.
/// # Returns
/// The quoted word, which a POSIX shell reads back as `word`.
pub(crate) fn shell_quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

/// Give the result of a write that already committed, or run the write once and keep
/// its result.
///
/// A retry of the attempt then skips the write, so that add or rm never runs twice.
/// A failed write keeps nothing, so a retry runs it again.
/// # Arguments
/// * `done` - The result of the write, once it committed.
/// * `write` - The write, run only when `done` is empty.
/// # Returns
/// The result of the write.
/// # Errors
/// Propagates the failure of the write.
async fn once<T: Clone>(
    done: &std::cell::RefCell<Option<T>>,
    write: impl std::future::Future<Output = Result<T, Error>>,
) -> Result<T, Error> {
    let prior = done.borrow().clone();
    if let Some(value) = prior {
        return Ok(value);
    }
    let value = write.await?;
    *done.borrow_mut() = Some(value.clone());
    Ok(value)
}

#[cfg(test)]
thread_local! {
    /// A test sets this, and the next attempt then fails its first read after the
    /// write with a lock timeout of SQLite, once.
    static READ_LOCKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Authenticate the locator/native binding, then enroll or remove paths, and list tracked status.
/// # Arguments
/// * `args` - Exact command suffix after add, rm or status.
/// * `verb` - The command, which enrolls or removes the requested paths before listing, or only lists.
/// # Returns
/// The exit status after the complete tracked state is printed: 0, or
/// [`HELD_STATUS`] when add held back a new top-level path.
/// # Errors
/// Propagates exact grammar, admission, capture, transaction and output failures.
/// A failed output after add or rm cannot undo its committed change.
/// # Panics
/// Panics if invoked within an already running Tokio runtime.
pub(crate) fn run(args: &[OsString], verb: Verb) -> Result<std::process::ExitCode, Error> {
    run_with(args, verb, admit)
}

/// Admit the locator and the native binding of one attempt.
/// # Arguments
/// * `repository` - Explicit existing repository path.
/// * `checkout` - Explicit exact registered identity.
/// * `read` - Whether the command only reads, so that it reads one snapshot and takes
///   no write lock.
/// # Returns
/// The admitted owner and its checkout view.
/// # Errors
/// Gives the refusals of [`crate::vcs_open::admit_existing`].
async fn admit(
    repository: std::path::PathBuf,
    checkout: String,
    read: bool,
) -> Result<
    (
        crate::storage::LocalOwnerRepository,
        crate::storage::CheckoutView,
    ),
    Error,
> {
    if read {
        crate::vcs_open::admit_existing_read(repository, checkout).await
    } else {
        crate::vcs_open::admit_existing(repository, checkout).await
    }
}

/// Run [`run`] with another admission, which a test gives.
/// # Arguments
/// * `args` - Exact command suffix after add, rm or status.
/// * `verb` - The command.
/// * `admit` - Opens the repository of each attempt, as [`admit`] does.
/// # Returns
/// The exit status after the output, as for [`run`].
/// # Errors
/// As for [`run`].
fn run_with<A, F>(args: &[OsString], verb: Verb, admit: A) -> Result<std::process::ExitCode, Error>
where
    A: Fn(std::path::PathBuf, String, bool) -> F,
    F: std::future::Future<
            Output = Result<
                (
                    crate::storage::LocalOwnerRepository,
                    crate::storage::CheckoutView,
                ),
                Error,
            >,
        >,
{
    let options = options(args, verb, limits())?;
    // The warnings of a write that committed. A lock timeout in a later read runs the
    // attempt again, and the second attempt then skips the write. So rm does not remove
    // again a path whose row it already dropped, and report that path as not tracked.
    let written: std::cell::RefCell<Option<(Vec<String>, bool)>> = std::cell::RefCell::new(None);
    let written = &written;
    let admit = &admit;
    let attempt = || {
        let options = options.clone();
        async move {
            // `status` only reads, so it reads one snapshot and takes no write lock.
            let (mut owner, view) = admit(
                options.repository.clone(),
                options.checkout.clone(),
                verb == Verb::Status,
            )
            .await?;
            let warnings = once(written, write(&mut owner, &view, verb, &options)).await?;
            #[cfg(test)]
            if READ_LOCKED.with(|slot| slot.replace(false)) {
                return Err(
                    crate::storage::StorageError::from(libsql::Error::SqliteFailure(
                        5,
                        "database is locked".into(),
                    ))
                    .into(),
                );
            }
            // Status reads a file only when its size, time, inode and change time do not
            // show that it is unchanged, or with --hash. Add and rm list after their write without a read.
            let changes = if verb == Verb::Status {
                owner
                    .checkout_status(
                        &view.checkout_id,
                        options.hash,
                        options.compartment.as_deref(),
                        crate::vcs_open::limits(),
                        limits(),
                    )
                    .await?
            } else {
                crate::storage::CheckoutStatus {
                    code: Some(
                        owner
                            .checkout_changes(
                                &view.checkout_id,
                                false,
                                crate::vcs_open::limits(),
                                limits(),
                            )
                            .await?,
                    ),
                    compartments: Vec::new(),
                    note: None,
                }
            };
            // Status names each other open leaf of the branch of the working copy, when
            // it covers the code.
            let stock = if verb == Verb::Status && changes.code.is_some() {
                owner
                    .other_leaves(&view.checkout_id, crate::vcs_open::limits())
                    .await?
            } else {
                Vec::new()
            };
            let root = view.registered_root.clone();
            Ok::<_, Error>((changes, stock, (warnings, root)))
        }
    };
    let (changes, stock, ((warnings, held), root)) = tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(crate::vcs_open::retry_locked(attempt, |error: &Error| {
            crate::vcs_open::is_locked(&**error)
        }))?;
    for warning in warnings {
        eprintln!("{warning}");
    }
    if let Some(note) = &changes.note {
        eprintln!("{note}");
    }
    use std::io::Write;
    let mut output = std::io::stdout().lock();
    writeln!(output, "{HEADING}")?;
    // Status names each path from the current folder, as `fossil status` does. Add and
    // rm name it from the root of the checkout, as `fossil add` and `fossil rm` do.
    let below = if verb == Verb::Status {
        crate::vcs_open::below_root(&root)
    } else {
        Vec::new()
    };
    for change in changes.code.iter().flatten() {
        let shown = crate::vcs_open::from_here(&change.path, &below);
        let state = letter(change.state);
        writeln!(output, "{state}\t{shown:?}")?;
    }
    for leaf in stock {
        writeln!(output, "{}", leaf_line(&leaf))?;
    }
    // Each compartment that the working copy shows, as a group with its heading, when it
    // has a working file or a note, or when --compartment names it.
    let named = changes.code.is_none();
    for part in &changes.compartments {
        let note = compartment_note(part);
        if part.changes.is_empty() && part.purged.is_empty() && note.is_none() && !named {
            continue;
        }
        writeln!(output, "{}", compartment_heading(part))?;
        for change in &part.changes {
            let shown = crate::vcs_open::from_here(&change.path, &below);
            writeln!(output, "{}\t{shown:?}", letter(change.state))?;
        }
        // A working file of the C that `gos v purge` removed has no row and no working
        // file, so status names it with the time of the purge, as `cat` does.
        for (path, at) in &part.purged {
            let shown = crate::vcs_open::from_here(path, &below);
            writeln!(output, "{shown}: purged on {at}")?;
        }
        if let Some(note) = note {
            writeln!(output, "{note}")?;
        }
    }
    Ok(if held {
        std::process::ExitCode::from(HELD_STATUS)
    } else {
        std::process::ExitCode::SUCCESS
    })
}

/// Give the letter of status for the state of a path.
///
/// Fossil's `status_report` in `checkin.c` ranks a removal first, then a missing file,
/// then an addition, then an edit. The library gives each path one state in that order.
/// Fossil prints `EXECUTABLE` or `UNEXEC` for a change of the executable bit alone, and
/// status prints `E` for it too.
/// # Arguments
/// * `state` - The state of the path.
/// # Returns
/// `R`, `E`, `A`, `D` or `!`.
fn letter(state: crate::storage::TrackedState) -> &'static str {
    use crate::storage::TrackedState;
    match state {
        TrackedState::Unchanged => "R",
        TrackedState::Edited => "E",
        TrackedState::Added => "A",
        TrackedState::Removed => "D",
        TrackedState::Missing => "!",
    }
}

/// Give the heading of the group of a compartment in `status`.
/// # Arguments
/// * `part` - The compartment.
/// # Returns
/// The heading, which names the compartment and the check-in C that the working copy
/// shows.
fn compartment_heading(part: &crate::storage::CompartmentStatus) -> String {
    match &part.shown {
        Some(hash) => format!("Compartment {} at check-in {hash}:", part.name),
        None => format!("Compartment {}, with no check-in yet:", part.name),
    }
}

/// Give the note of `status` for a compartment that is behind the tip of its branch.
/// # Arguments
/// * `part` - The compartment.
/// # Returns
/// A `NOTE` that the compartment stays at its C, with the reason, when the working copy
/// cannot take the tip in. A `NOTE` that names the tip and `gos v update` when it can.
/// `None` when the working copy shows the tip.
fn compartment_note(part: &crate::storage::CompartmentStatus) -> Option<String> {
    let tip = part
        .tip
        .as_ref()
        .filter(|tip| part.shown.as_ref() != Some(*tip))?;
    Some(match &part.held {
        Some(reason) => format!(
            "NOTE: the compartment {} stays behind the tip of its branch, {tip}: {reason}.",
            part.name
        ),
        None => format!(
            "NOTE: the compartment {} is behind the tip of its branch, {tip}. Run gos v update, or commit, to take it in.",
            part.name
        ),
    })
}

/// Give the line of `status` for another open leaf of the branch of the working copy.
/// # Arguments
/// * `leaf` - The leaf.
/// # Returns
/// A `NOTE` that the branch moved on, with the update that follows it, or a `WARNING`
/// of a fork, with the merge in a stock clone that joins it, as `docs/vcs.md` says.
fn leaf_line(leaf: &crate::storage::OtherLeaf) -> String {
    let who = format!("by {}, {}", leaf.user, leaf.date);
    if leaf.fork {
        format!(
            "WARNING: {} has a second open leaf, {} ({who}). Gossil has no merge yet: merge the two leaves in a stock clone, as the section \"Public artifacts that stock Fossil adds\" of docs/vcs.md says.",
            leaf.branch, leaf.hash
        )
    } else {
        format!(
            "NOTE: {} moved to {} ({who}). Run gos v update to move the working copy there.",
            leaf.branch, leaf.hash
        )
    }
}

#[cfg(test)]
mod tests {
    //! Check explicit selectors, repeated path options and argument ceilings.
    use super::*;
    /// The line of another open leaf names its branch, its hash, its user and its date,
    /// whoever wrote it: a note where the branch moved, and a warning for a fork.
    #[test]
    fn the_leaf_line_names_a_move_and_a_fork() {
        let mut leaf = crate::storage::OtherLeaf {
            hash: "abc".into(),
            branch: "trunk".into(),
            user: "ann".into(),
            date: "2026-12-02 09:00:00".into(),
            fork: false,
        };
        assert_eq!(
            leaf_line(&leaf),
            "NOTE: trunk moved to abc (by ann, 2026-12-02 09:00:00). Run gos v update to move the working copy there."
        );
        leaf.fork = true;
        assert!(
            leaf_line(&leaf).starts_with(
                "WARNING: trunk has a second open leaf, abc (by ann, 2026-12-02 09:00:00). Gossil has no merge yet"
            )
        );
    }
    /// The held line quotes each command for a POSIX shell, and its pattern matches
    /// only the held name, even when the name holds a glob character.
    #[test]
    fn the_held_line_quotes_for_a_shell_and_escapes_the_pattern() {
        assert_eq!(shell_quote("a b"), "'a b'");
        assert_eq!(shell_quote("it's $x `y`"), "'it'\\''s $x `y`'");
        assert_eq!(glob_literal("x[1]*?.md"), "x[[]1][*][?].md");
        let line = held_line(
            &crate::storage::HeldPath {
                name: "x[1]'s".into(),
                folder: true,
            },
            "trunk",
            &["src".to_owned()],
        );
        // From the folder `src`, the share command names the path from there, and the
        // pattern stays from the root.
        assert!(
            line.contains("run gos v add --path '../x[1]'\\''s'. To keep"),
            "{line}"
        );
        assert!(
            line.contains("gos v compartment edit NAME --add-path 'x[[]1]'\\''s/*', or gos v compartment new NAME --path 'x[[]1]'\\''s/*'"),
            "{line}"
        );
        let limits = crate::glob::Limits {
            list_bytes: 1024,
            candidate_bytes: 1024,
            patterns: 8,
            expression_bytes: 4096,
        };
        for name in ["x[1]", "a*b", "q?", "plain"] {
            let pattern = format!("{}/*", glob_literal(name));
            let glob = crate::glob::glob_create(Some(pattern.as_bytes()), limits).unwrap();
            assert!(
                glob.glob_match(format!("{name}/f").as_bytes()).unwrap() > 0,
                "{name}"
            );
            let other = format!("{}z/f", &name[..name.len() - 1]);
            assert_eq!(glob.glob_match(other.as_bytes()).unwrap(), 0, "{name}");
        }
        let one = glob_literal("x1");
        let glob = crate::glob::glob_create(
            Some(format!("{}/*", glob_literal("x[1]")).as_bytes()),
            limits,
        )
        .unwrap();
        assert_eq!(glob.glob_match(format!("{one}/f").as_bytes()).unwrap(), 0);
    }
    /// Each state has its own letter.
    #[test]
    fn each_state_has_its_letter() {
        use crate::storage::TrackedState;
        assert_eq!(
            [
                TrackedState::Unchanged,
                TrackedState::Edited,
                TrackedState::Added,
                TrackedState::Removed,
                TrackedState::Missing,
            ]
            .map(letter),
            ["R", "E", "A", "D", "!"]
        );
    }
    /// A write runs once. Its kept result answers a retry without a second run, and a
    /// failed write keeps nothing, so the next attempt runs it.
    /// # Panics
    /// Panics if a write runs twice after it passed, or a failure is kept.
    #[tokio::test]
    async fn a_committed_write_is_not_run_again() {
        let done = std::cell::RefCell::new(None);
        let runs = std::cell::Cell::new(0);
        let write = |pass: bool| {
            runs.set(runs.get() + 1);
            async move {
                if pass {
                    Ok(vec!["warned".to_owned()])
                } else {
                    Err::<Vec<String>, Error>("database is locked".into())
                }
            }
        };
        assert!(once(&done, write(false)).await.is_err());
        assert!(done.borrow().is_none());
        assert_eq!(once(&done, write(true)).await.unwrap(), ["warned"]);
        let calls = runs.get();
        // The retry gets the kept warnings, and never awaits the failing write.
        assert_eq!(
            once(&done, std::future::ready(Err("ran twice".into())))
                .await
                .unwrap(),
            ["warned"]
        );
        assert_eq!(runs.get(), calls);
    }
    /// An rm of a pending addition whose first read after the write fails with a lock
    /// timeout runs once more, and the second attempt skips the write. So rm passes and
    /// does not refuse the path, whose row it already dropped, as not tracked.
    /// # Panics
    /// Panics if rm fails, or if the path is still tracked.
    #[test]
    fn a_read_that_fails_after_rm_skips_the_write_on_its_retry() {
        use crate::storage::{InitializeOptions, LocalOwnerRepository};
        let temp = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(temp.path()).unwrap();
        let (repo, root) = (base.join("repo.fossil"), base.join("root"));
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("f"), b"f").unwrap();
        let bounds = crate::vcs_open::limits();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let mut owner = LocalOwnerRepository::initialize(
                &repo,
                InitializeOptions {
                    repository_id: "0123456789abcdef0123456789abcdef01234567",
                    owner_id: "owner",
                    date: "2026-11-20T00:00:00",
                    user: b"Owner",
                    password: "secret",
                    sha1: false,
                    content_limits: bounds.content,
                    parse_limits: bounds.parser,
                },
            )
            .await
            .unwrap();
            owner
                .register_checkout("work", &root, bounds)
                .await
                .unwrap();
        });
        drop(runtime);
        // The test opens the repository by its path, with no locator.
        let admitted = |repository: std::path::PathBuf, checkout: String, read: bool| async move {
            let mut owner = if read {
                LocalOwnerRepository::open_read_only(&repository, bounds).await?
            } else {
                LocalOwnerRepository::open(&repository, bounds).await?
            };
            let view = owner.checkout_view(&checkout, bounds).await?;
            Ok::<_, Error>((owner, view))
        };
        let named: Vec<OsString> = [
            "--repository".as_ref(),
            repo.as_os_str(),
            "--checkout".as_ref(),
            "work".as_ref(),
            "--path".as_ref(),
            "f".as_ref(),
        ]
        .iter()
        .map(OsString::from)
        .collect();
        assert_eq!(
            run_with(&named, Verb::Add, admitted).unwrap(),
            std::process::ExitCode::SUCCESS
        );
        READ_LOCKED.with(|slot| slot.set(true));
        let removed = run_with(&named, Verb::Remove, admitted);
        let fired = !READ_LOCKED.with(|slot| slot.replace(false));
        assert_eq!(removed.unwrap(), std::process::ExitCode::SUCCESS);
        assert!(fired, "the read never failed");
        let paths = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(async {
                let (mut owner, view) = admitted(repo.clone(), "work".into(), true).await.unwrap();
                owner
                    .tracked_paths(&view.checkout_id, bounds, limits())
                    .await
                    .unwrap()
            });
        assert!(paths.is_empty());
    }
    /// Exact bounded grammar rejects unknown flags, duplicate selectors and status paths.
    #[test]
    fn grammar_is_explicit_and_bounded() {
        let args = |values: &[&str]| values.iter().map(OsString::from).collect::<Vec<_>>();
        let options = |args: &[OsString], add: bool| {
            options(args, if add { Verb::Add } else { Verb::Status }, limits())
        };
        let base = ["--repository", "repo", "--checkout", "work"];
        assert!(options(&args(&base), false).is_ok());
        assert!(options(&args(&base), true).is_err());
        for suffix in [
            vec!["--path", "a"],
            vec!["--private", "yes"],
            vec!["--checkout", "other"],
            vec!["--root", "root"],
            vec!["extra"],
            vec!["--repository", "other"],
        ] {
            let mut values = base.to_vec();
            values.extend(suffix);
            assert!(options(&args(&values), false).is_err());
        }
        // Status takes --hash once, with no value; add and rm do not take it.
        let mut hashed = base.to_vec();
        hashed.push("--hash");
        assert!(options(&args(&hashed), false).unwrap().hash);
        assert!(!options(&args(&base), false).unwrap().hash);
        hashed.push("--hash");
        assert!(options(&args(&hashed), false).is_err());
        let mut named = base.to_vec();
        named.extend(["--path", "a", "--hash"]);
        assert!(options(&args(&named), true).is_err());
        assert!(super::options(&args(&named), Verb::Remove, limits()).is_err());
        let mut extra = base.to_vec();
        extra.extend(["--path", "a"]);
        assert_eq!(
            options(&args(&extra), false).err().unwrap().to_string(),
            "status does not know the option --path\nUsage: gos v status [--repository REPO] [--checkout ID] [--hash] [--compartment NAME]"
        );
        // A positional file of status, add and rm names what the command takes.
        let mut file = base.to_vec();
        file.push("a.txt");
        assert!(
            options(&args(&file), false)
                .err()
                .unwrap()
                .to_string()
                .starts_with("status takes no file, but was given \"a.txt\"")
        );
        assert!(
            options(&args(&file), true)
                .err()
                .unwrap()
                .to_string()
                .starts_with("add takes each file with --path, as in --path \"a.txt\"")
        );
        let mut twice = base.to_vec();
        twice.extend(["--checkout", "again"]);
        assert!(
            options(&args(&twice), false)
                .err()
                .unwrap()
                .to_string()
                .starts_with("status --checkout is given twice")
        );
        let valid = args(&[
            "--repository",
            "repo",
            "--checkout",
            "work",
            "--path",
            "a",
            "--path",
            "b",
        ]);
        assert_eq!(options(&valid, true).unwrap().paths, ["a", "b"]);
        // rm takes the grammar of add, and names itself in its refusals.
        assert_eq!(
            super::options(&valid, Verb::Remove, limits())
                .unwrap()
                .paths,
            ["a", "b"]
        );
        assert_eq!(
            super::options(&args(&base), Verb::Remove, limits())
                .err()
                .unwrap()
                .to_string(),
            "rm requires at least one --path PATH"
        );
        assert_eq!(
            super::options(
                &args(&["--repository", "repo", "--checkout", "work", "--root", "r"]),
                Verb::Remove,
                limits()
            )
            .err()
            .unwrap()
            .to_string(),
            "rm does not know the option --root\nUsage: gos v rm [--repository REPO] [--checkout ID] --path PATH [--path PATH ...]"
        );
        assert_eq!(
            [Verb::Add, Verb::Remove, Verb::Status].map(Verb::name),
            ["add", "rm", "status"]
        );
    }
    /// Add takes `--dotfiles` with no value and `--ignore` and `--clean` with a list,
    /// each at most once. Rm and status take none of them.
    /// # Panics
    /// Panics if a walk option is parsed wrongly or accepted where it is refused.
    #[test]
    fn walk_options_belong_to_add_alone() {
        let args = |values: &[&str]| values.iter().map(OsString::from).collect::<Vec<_>>();
        let base = ["--repository", "repo", "--checkout", "work", "--path", "d"];
        let with = |extra: &[&str]| {
            let mut values = base.to_vec();
            values.extend_from_slice(extra);
            args(&values)
        };
        let parsed = options(
            &with(&["--dotfiles", "--ignore", "*.o", "--clean", ""]),
            Verb::Add,
            limits(),
        )
        .unwrap();
        assert_eq!(
            parsed.walk,
            crate::storage::AddOptions {
                dotfiles: true,
                ignore: Some("*.o".into()),
                clean: Some(String::new()),
                compartments_only: false,
            }
        );
        // `--dotfiles` before `--path` takes no value from it.
        let first = args(&[
            "--dotfiles",
            "--repository",
            "repo",
            "--checkout",
            "work",
            "--path",
            "d",
        ]);
        assert!(options(&first, Verb::Add, limits()).unwrap().walk.dotfiles);
        assert_eq!(
            options(&with(&[]), Verb::Add, limits()).unwrap().walk,
            crate::storage::AddOptions::default()
        );
        for refused in [
            vec!["--dotfiles", "--dotfiles"],
            vec!["--ignore", "a", "--ignore", "b"],
            vec!["--clean", "a", "--clean", "b"],
            vec!["--ignore"],
        ] {
            assert!(options(&with(&refused), Verb::Add, limits()).is_err());
        }
        for verb in [Verb::Remove, Verb::Status] {
            for extra in [
                vec!["--dotfiles"],
                vec!["--ignore", "a"],
                vec!["--clean", "a"],
            ] {
                assert!(options(&with(&extra), verb, limits()).is_err());
            }
        }
        let long = "x".repeat((1 << 20) + 1);
        assert_eq!(
            options(&with(&["--ignore", &long]), Verb::Add, limits())
                .err()
                .unwrap()
                .to_string(),
            "an ignore pattern list has more than 1048576 bytes"
        );
        // A list that is not UTF-8 is refused, for each option.
        for option in ["--ignore", "--clean"] {
            use std::os::unix::ffi::OsStrExt;
            let mut values = with(&[option]);
            values.push(std::ffi::OsStr::from_bytes(b"\xff").to_owned());
            assert_eq!(
                options(&values, Verb::Add, limits())
                    .err()
                    .unwrap()
                    .to_string(),
                "an ignore pattern list must be UTF-8"
            );
        }
        assert_eq!(
            options(
                &args(&["--repository", "r", "--bad", "x"]),
                Verb::Add,
                limits()
            )
            .err()
            .unwrap()
            .to_string(),
            "add does not know the option --bad\nUsage: gos v add [--repository REPO] [--checkout ID] --path PATH [--path PATH ...] [--dotfiles] [--ignore CSG] [--clean CSG]"
        );
    }
    /// A command names as many paths as the ceiling, and one more is refused with a
    /// plain message.
    /// # Panics
    /// Panics if the ceiling is refused or one more path is accepted.
    #[test]
    fn path_count_ceiling_is_inclusive_and_plain() {
        let small = TrackingLimits {
            paths: 3,
            ..limits()
        };
        let mut args: Vec<OsString> = ["--repository", "repo", "--checkout", "work"]
            .map(OsString::from)
            .to_vec();
        for index in 0..3 {
            args.extend([OsString::from("--path"), format!("file-{index}").into()]);
        }
        assert_eq!(options(&args, Verb::Add, small).unwrap().paths.len(), 3);
        args.extend([OsString::from("--path"), OsString::from("one-more")]);
        assert_eq!(
            options(&args, Verb::Add, small).err().unwrap().to_string(),
            "add names more than the 3 paths that one command may name"
        );
        assert_eq!(
            options(&args, Verb::Remove, small)
                .err()
                .unwrap()
                .to_string(),
            "rm names more than the 3 paths that one command may name"
        );
    }
    /// Refuse empty, oversized or NUL-containing IDs and oversized path arguments.
    /// # Panics
    /// Panics if an invalid selector or path is accepted or returns the wrong error.
    #[test]
    fn selector_and_path_ceiling_errors_are_explicit() {
        let args = |id: &str, path: &str| {
            ["--repository", "repo", "--checkout", id, "--path", path].map(OsString::from)
        };
        for id in [String::new(), "x".repeat(1025), "a\0b".to_owned()] {
            assert_eq!(
                options(&args(&id, "file"), Verb::Add, limits())
                    .err()
                    .unwrap()
                    .to_string(),
                "checkout identity limit or spelling"
            );
        }
        assert_eq!(
            options(&args("work", &"x".repeat(4097)), Verb::Remove, limits())
                .err()
                .unwrap()
                .to_string(),
            "tracking path limit"
        );
    }
}
