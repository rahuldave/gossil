//! Make, edit, list and show the compartments of a repository with `gos v compartment`.
//!
//! `compartment new NAME` writes, in one transaction, a private artifact entity of the
//! bound Gest project, its `compartment` declaration of a native compartment with the
//! role `agentic`, the record carrier and the `g_compartment` row. A private compartment
//! gets no config row (D3 of the compartment addressing amendment, as changed). The ticket
//! holds the path patterns of the compartment in its J field `gossil_paths` (point t).
//! The patterns come from `--path PATTERN`, each once, or from a working file in the
//! form of a `.gitignore` with `--paths-from FILE`, or `-` for standard input (D4). With
//! neither, the compartment takes the four patterns `.agents/*`, `.claude/*`, `.jlog/*`
//! and `.agent/*`, less each pattern that another compartment holds (point u).
//!
//! `new` refuses a pattern that names the folder `.gossil`, and two compartments that
//! claim one pattern or one known path (point s). The known paths are the tracked paths
//! of each working copy and the working files of the current working copy. No
//! compartment branch exists yet, so no tip of such a branch adds a path. It lists each
//! tracked working file that a new pattern matches, which stays on its code branch
//! (decision 4).
//!
//! `compartment edit NAME` adds patterns with `--add-path`, removes them with
//! `--remove-path`, or replaces the list with `--paths-from`. It writes one private ticket
//! change through `edit_compartment_paths` in `src/storage/paths_edit.rs`, keeps each rule
//! of `new`, and refuses a list that would take a path from its compartment. It prints each
//! pattern added and removed, the new list, and a `NOTE:` line for each tracked working
//! file of the code that a new pattern matches and each untracked working file that no
//! pattern claims any more.
//!
//! `compartment list` prints one line for each compartment, and `compartment show NAME`
//! prints one compartment, with `--paths` only its patterns, in the form that
//! `--paths-from` reads. Only `main` is shared, and every other compartment is private
//! (D2). Only a shared compartment has a config row, which `verify` checks (D3, as changed
//! on 2026-12-09), because a stock clone of the SQLite file keeps every config row.
//!
//! `add` and `commit` read the patterns, through `path_claims` in
//! `src/storage/repository/path_roles.rs`.
//!
//! The exit statuses are these:
//! - 64 for a usage error, a bad name or a bad pattern;
//! - 69 for `--paths`, or `edit`, of a compartment with no list;
//! - 74 for an I/O or storage failure;
//! - 78 for a missing project, an unknown or repeated name, an overlap, or a repository
//!   that no command can use. It is also the status of an edit that removes a pattern
//!   that the list lacks, adds one that it holds, or takes a path from its compartment.
//!
//! ## Recommendations
//! Keep the usage in step with the help table, and the printed lines in step with the
//! user guides.
use crate::change_record::{Backend, CompartmentDeclaration, EntityId, Record, Role};
use crate::compartment_paths::{DEFAULT_PATTERNS, check_list, find_overlap, parse_lines};
use crate::product::issue::{IssueFailure, NOT_BOUND};
use crate::storage::{CompartmentEntry, PrivateRecordWrite};
use std::{ffi::OsString, io::Read, io::Write, path::PathBuf};

/// The usage of `compartment`.
pub(crate) const USAGE: &str = "Usage: gossil vcs compartment new NAME [--role agentic] [--path PATTERN]... [--paths-from FILE] [--repository REPO]\n       gossil vcs compartment edit NAME [--add-path PATTERN]... [--remove-path PATTERN]... [--paths-from FILE] [--repository REPO]\n       gossil vcs compartment list [--repository REPO]\n       gossil vcs compartment show NAME [--paths] [--repository REPO]";

/// The most bytes that `--paths-from` reads.
const PATHS_FROM_BYTES: u64 = 4 << 20;

/// Where the patterns of a new compartment come from.
#[derive(Debug, PartialEq)]
enum Patterns {
    /// The default list, less the patterns that another compartment holds.
    Default,
    /// The patterns of `--path`, in order.
    Given(Vec<String>),
    /// The working file of `--paths-from`, or `-` for standard input.
    From(PathBuf),
}

/// The change of `compartment edit`.
#[derive(Debug, PartialEq)]
enum EditChange {
    /// The patterns of `--add-path` and `--remove-path`, in order.
    Patch {
        /// The patterns to add.
        add: Vec<String>,
        /// The patterns to remove.
        remove: Vec<String>,
    },
    /// The working file of `--paths-from`, or `-` for standard input, whose list replaces
    /// the whole list.
    Replace(PathBuf),
}

/// The parsed arguments of `compartment`.
#[derive(Debug, PartialEq)]
enum Request {
    /// Print the usage.
    Help,
    /// Make a compartment.
    New {
        /// The repository, or `None` for the repository of the current checkout.
        repository: Option<PathBuf>,
        /// The name.
        name: String,
        /// Where the patterns come from.
        patterns: Patterns,
    },
    /// Change the path patterns of a compartment.
    Edit {
        /// The repository, or `None` for the repository of the current checkout.
        repository: Option<PathBuf>,
        /// The name.
        name: String,
        /// The change.
        change: EditChange,
    },
    /// List the compartments.
    List {
        /// The repository, or `None` for the repository of the current checkout.
        repository: Option<PathBuf>,
    },
    /// Show one compartment.
    Show {
        /// The repository, or `None` for the repository of the current checkout.
        repository: Option<PathBuf>,
        /// The name.
        name: String,
        /// Whether to print only the patterns.
        paths: bool,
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

/// The longest name of a compartment, in bytes.
const NAME_BYTES: usize = 255;

/// Check the name of a new compartment.
///
/// A name is not blank, has no white space at either end, holds no control character,
/// does not start with `-`, and has at most 255 bytes. It is not `main` or `issues`, the
/// fixed names of the implicit compartments, in any letter case, since a reader of a list
/// could not tell `Main` from `main`. It is no kind word of a wikilink, such as `task` or
/// `checkin`, in any letter case, since a link `[[task:x]]` would then name two things (WKL-02
/// of the wikilinks amendment). It holds no syntax of a wikilink, by
/// [`crate::wikilink::prefix_syntax`], since no link could then use it as its prefix.
/// # Arguments
/// * `name` - The name.
/// # Returns
/// Success for a valid name.
/// # Errors
/// Refuses each other name with status 64.
fn check_name(name: &str) -> Result<(), IssueFailure> {
    let reason = if name.trim().is_empty() {
        "is empty or blank"
    } else if name != name.trim() {
        "starts or ends with white space"
    } else if name.len() > NAME_BYTES {
        "is longer than 255 bytes"
    } else if name.chars().any(char::is_control) {
        "holds a control character, such as a tab or a newline"
    } else if name.starts_with('-') {
        "starts with -, which reads as an option"
    } else if crate::storage::FIXED_COMPARTMENT_NAMES
        .iter()
        .any(|fixed| fixed.eq_ignore_ascii_case(name))
    {
        "is the fixed name of an implicit compartment, main or issues, in some letter case"
    } else if crate::wikilink::KindWord::ALL
        .iter()
        .any(|word| word.as_str().eq_ignore_ascii_case(name))
    {
        // A link `[[task:x]]` would mean two things (WKL-02 of the wikilinks amendment).
        "is a kind word of a wikilink, task, artifact, change, checkin, point or git, in some letter case"
    } else if let Some(reason) = crate::wikilink::prefix_syntax(name) {
        // No link `[[NAME:PATH]]` could name the compartment (WKL-02).
        reason
    } else {
        return Ok(());
    };
    Err(usage(&format!(
        "the compartment name {} {reason}",
        name.escape_debug()
    )))
}

/// Parse the arguments of `compartment`.
/// # Arguments
/// * `args` - The arguments after `compartment`.
/// # Returns
/// The request.
/// # Errors
/// Refuses a missing or unknown subcommand, an unknown or repeated option, a missing
/// value or name, a role other than `agentic`, `--path` with `--paths-from`, and an
/// argument that is not UTF-8, with status 64.
fn request(args: &[OsString]) -> Result<Request, IssueFailure> {
    let mut args = args.iter();
    let verb = match args.next().and_then(|arg| arg.to_str()) {
        Some(verb @ ("new" | "edit" | "list" | "show")) => verb,
        Some("--help" | "-h") => return Ok(Request::Help),
        _ => {
            return Err(usage(
                "compartment needs the subcommand new, edit, list or show",
            ));
        }
    };
    let (mut repository, mut role, mut from) = (None, None, None);
    let (mut name, mut given, mut paths) = (None, Vec::new(), false);
    let mut removed = Vec::new();
    while let Some(arg) = args.next() {
        let text = arg
            .to_str()
            .ok_or_else(|| usage("compartment arguments must be UTF-8"))?;
        if matches!(text, "--help" | "-h") {
            return Ok(Request::Help);
        }
        if text == "--paths" && verb == "show" {
            if paths {
                return Err(usage("--paths is given twice"));
            }
            paths = true;
            continue;
        }
        let mut value = |label: &str| {
            args.next()
                .filter(|value| !value.is_empty())
                .ok_or_else(|| usage(&format!("{label} needs a value")))
                .and_then(|value| {
                    value
                        .to_str()
                        .map(str::to_owned)
                        .ok_or_else(|| usage(&format!("{label} must be UTF-8")))
                })
        };
        let slot = match text {
            "--repository" => &mut repository,
            "--role" if verb == "new" => &mut role,
            "--paths-from" if matches!(verb, "new" | "edit") => &mut from,
            "--path" if verb == "new" => {
                given.push(value(text)?);
                continue;
            }
            "--add-path" if verb == "edit" => {
                given.push(value(text)?);
                continue;
            }
            "--remove-path" if verb == "edit" => {
                removed.push(value(text)?);
                continue;
            }
            _ if !text.starts_with('-') && verb != "list" && name.is_none() => {
                name = Some(text.to_owned());
                continue;
            }
            _ => return Err(usage(&format!("unknown compartment argument {text}"))),
        };
        if slot.is_some() {
            return Err(usage(&format!("{text} is given twice")));
        }
        *slot = Some(value(text)?);
    }
    let repository = repository.map(PathBuf::from);
    if verb == "list" {
        return Ok(Request::List { repository });
    }
    let name = name.ok_or_else(|| usage(&format!("compartment {verb} needs NAME")))?;
    if verb == "show" {
        return Ok(Request::Show {
            repository,
            name,
            paths,
        });
    }
    if verb == "edit" {
        let change = match (given.is_empty() && removed.is_empty(), from) {
            (true, None) => {
                return Err(usage(
                    "compartment edit needs --add-path, --remove-path or --paths-from",
                ));
            }
            (true, Some(file)) => EditChange::Replace(PathBuf::from(file)),
            (false, Some(_)) => {
                return Err(usage(
                    "give --add-path and --remove-path, or --paths-from, not both",
                ));
            }
            (false, None) => {
                if !given.is_empty() {
                    check_list(&given).map_err(|why| usage(&format!("--add-path: {why}")))?;
                }
                for pattern in &removed {
                    crate::compartment_paths::check_list(std::slice::from_ref(pattern))
                        .map_err(|why| usage(&format!("--remove-path: {why}")))?;
                }
                if let Some(both) = given.iter().find(|pattern| removed.contains(pattern)) {
                    return Err(usage(&format!(
                        "the pattern {both:?} is given to both --add-path and --remove-path"
                    )));
                }
                let mut seen = std::collections::BTreeSet::new();
                if let Some(twice) = removed.iter().find(|pattern| !seen.insert(*pattern)) {
                    return Err(usage(&format!(
                        "--remove-path gives the pattern {twice:?} twice"
                    )));
                }
                EditChange::Patch {
                    add: given,
                    remove: removed,
                }
            }
        };
        return Ok(Request::Edit {
            repository,
            name,
            change,
        });
    }
    match role.as_deref() {
        None | Some("agentic") => {}
        Some(other) => {
            return Err(usage(&format!(
                "compartment new takes only --role agentic, not {other}"
            )));
        }
    }
    check_name(&name)?;
    let patterns = match (given.is_empty(), from) {
        (true, None) => Patterns::Default,
        (false, None) => {
            check_list(&given).map_err(|why| usage(&why))?;
            Patterns::Given(given)
        }
        (true, Some(file)) => Patterns::From(PathBuf::from(file)),
        (false, Some(_)) => return Err(usage("give --path or --paths-from, not both")),
    };
    Ok(Request::New {
        repository,
        name,
        patterns,
    })
}

/// Read the patterns of `--paths-from`.
/// # Arguments
/// * `file` - The working file, or `-` for standard input.
/// # Returns
/// The patterns, in the order of their lines.
/// # Errors
/// Refuses a working file that cannot be read, with status 74, and text that is not
/// UTF-8, over 4 MiB, or that [`parse_lines`] refuses, with status 64.
fn read_patterns(file: &std::path::Path) -> Result<Vec<String>, IssueFailure> {
    let mut bytes = Vec::new();
    let read = if file.as_os_str() == "-" {
        std::io::stdin()
            .lock()
            .take(PATHS_FROM_BYTES + 1)
            .read_to_end(&mut bytes)
    } else {
        std::fs::File::open(file)
            .and_then(|handle| handle.take(PATHS_FROM_BYTES + 1).read_to_end(&mut bytes))
    };
    read.map_err(|error| {
        IssueFailure::new(
            74,
            format!(
                "gossil: --paths-from {} cannot be read: {error}",
                file.display()
            ),
        )
    })?;
    if bytes.len() as u64 > PATHS_FROM_BYTES {
        return Err(usage(&format!(
            "--paths-from {} is longer than 4 MiB",
            file.display()
        )));
    }
    let text = String::from_utf8(bytes)
        .map_err(|_| usage(&format!("--paths-from {} is not UTF-8", file.display())))?;
    parse_lines(&text).map_err(|why| usage(&format!("--paths-from {}: {why}", file.display())))
}

/// Map an error of the storage or of the runtime to a failure.
/// # Arguments
/// * `error` - The error.
/// # Returns
/// The failure of [`IssueFailure::from_error`].
fn failure_of<E: std::error::Error + 'static>(error: E) -> IssueFailure {
    IssueFailure::from_error(&error)
}

/// Map a value that an encoder refuses to a failure.
/// # Arguments
/// * `what` - The refusal.
/// # Returns
/// The failure with status 74.
fn value_failure(what: impl std::fmt::Display) -> IssueFailure {
    IssueFailure::new(74, format!("gossil: compartment: {what}"))
}

/// Give each working file below a root, as a path from the root with `/`.
///
/// The walk leaves out the folders `.gossil` and `.git` at the root, and enters no
/// symbolic link, which it gives as a path. A name that is not UTF-8, and a folder that
/// cannot be read, are left out, because no pattern can match them in this build.
/// # Arguments
/// * `root` - The root of the working copy.
/// # Returns
/// The paths, in the order of the walk.
fn working_files(root: &std::path::Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut folders = vec![(root.to_path_buf(), String::new())];
    while let Some((folder, prefix)) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if prefix.is_empty() && (name == ".gossil" || name == ".git") {
                continue;
            }
            let path = format!("{prefix}{name}");
            // An entry whose type cannot be read counts as a path, which only makes the
            // check of overlaps stricter.
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                folders.push((entry.path(), format!("{path}/")));
            } else {
                found.push(path);
            }
        }
    }
    found
}

/// Say which compartment already holds a name, or which two claim one path.
/// # Arguments
/// * `entries` - The compartments of the repository.
/// * `name` - The name of the new compartment.
/// * `patterns` - Its patterns.
/// * `paths` - The known paths.
/// # Returns
/// The refusal with status 78, or `None`.
fn conflict(
    entries: &[CompartmentEntry],
    name: &str,
    patterns: &[String],
    paths: &[String],
) -> Option<IssueFailure> {
    // A name that differs from another only in letter case would read as the same name.
    if let Some(entry) = entries
        .iter()
        .find(|entry| entry.name.eq_ignore_ascii_case(name))
    {
        return Some(IssueFailure::new(
            78,
            format!(
                "gossil: the compartment {} already exists, and a name may not differ from another only in letter case; give another NAME",
                entry.name
            ),
        ));
    }
    overlap(entries, name, patterns, paths)
}

/// Say which compartment and which new patterns claim one pattern or one known path.
///
/// Only a pair with the new patterns counts. Two older compartments may meet on a path
/// that an add tracked later, and that path stays on its branch (decision 4).
/// # Arguments
/// * `entries` - The other compartments.
/// * `name` - The name of the compartment that takes the new patterns.
/// * `patterns` - The new patterns.
/// * `paths` - The known paths.
/// # Returns
/// The refusal with status 78, or `None`.
fn overlap(
    entries: &[CompartmentEntry],
    name: &str,
    patterns: &[String],
    paths: &[String],
) -> Option<IssueFailure> {
    let new = (name.to_owned(), patterns.to_vec());
    for entry in entries {
        let Some(list) = &entry.paths else {
            continue;
        };
        let pair = [(entry.name.clone(), list.clone()), new.clone()];
        match find_overlap(&pair, paths.iter().map(String::as_str)) {
            Ok(None) => {}
            Ok(Some(overlap)) => {
                return Some(IssueFailure::new(78, format!("gossil: {overlap}")));
            }
            Err(why) => return Some(value_failure(why)),
        }
    }
    None
}

/// Give the result of the write of `compartment new`.
///
/// When the compartments read after the write explain its refusal, for example a name
/// that a run at the same time took, the command gives the refusal that a later run
/// gets. A lock timeout stays as it is, so that the command tries once more.
/// # Arguments
/// * `written` - The result of the write.
/// * `again` - The compartments read after the write, or `None` when the read failed.
/// * `name` - The name of the new compartment.
/// * `patterns` - Its patterns.
/// * `known` - The known paths.
/// # Returns
/// The registry ID when the write passed.
/// # Errors
/// Gives the refusal of [`conflict`], or else the refusal of the write.
fn settle(
    written: Result<String, IssueFailure>,
    again: Option<Vec<CompartmentEntry>>,
    name: &str,
    patterns: &[String],
    known: &[String],
) -> Result<String, IssueFailure> {
    match written {
        Ok(id) => Ok(id),
        Err(failure) if failure.locked => Err(failure),
        Err(failure) => Err(again
            .and_then(|entries| conflict(&entries, name, patterns, known))
            .unwrap_or(failure)),
    }
}

/// Map an error of a selection or an admission to a failure.
/// # Arguments
/// * `error` - The error.
/// # Returns
/// The failure of [`IssueFailure::from_error`].
fn boxed_failure(error: Box<dyn std::error::Error>) -> IssueFailure {
    IssueFailure::from_error(&*error)
}

/// What `compartment new` made.
struct Made {
    /// The registry ID.
    id: String,
    /// The patterns.
    patterns: Vec<String>,
    /// Each default pattern that another compartment holds, with that compartment.
    held: Vec<(String, String)>,
    /// Each tracked path that a pattern matches.
    tracked: Vec<String>,
}

/// Make the compartment in one transaction.
/// # Arguments
/// * `repository` - The repository.
/// * `checkout` - The checkout of the current folder.
/// * `name` - The name.
/// * `given` - The patterns that the command gave, or `None` for the default list.
/// # Returns
/// What the command made.
/// # Errors
/// Refuses a checkout without a bound project, a repeated name, an overlap, and the
/// refusals of the checks and of the write.
async fn new(
    repository: PathBuf,
    checkout: String,
    name: &str,
    given: Option<&[String]>,
) -> Result<Made, IssueFailure> {
    let (mut owner, view) = crate::vcs_open::admit_existing(repository, checkout)
        .await
        .map_err(boxed_failure)?;
    let limits = crate::product::issue::limits();
    let project = owner
        .bound_project(&view.checkout_id, limits)
        .await
        .map_err(failure_of)?
        .ok_or_else(|| IssueFailure::new(78, NOT_BOUND))?;
    let entries = owner
        .compartments(limits.admission)
        .await
        .map_err(failure_of)?;
    let mut held: Vec<(String, String)> = Vec::new();
    let patterns: Vec<String> = match given {
        Some(given) => given.to_vec(),
        None => DEFAULT_PATTERNS
            .iter()
            .filter(|pattern| {
                let owner = entries.iter().find(|entry| {
                    entry
                        .paths
                        .as_ref()
                        .is_some_and(|list| list.iter().any(|held| held == *pattern))
                });
                if let Some(entry) = owner {
                    held.push((pattern.to_string(), entry.name.clone()));
                }
                owner.is_none()
            })
            .map(|pattern| (*pattern).to_owned())
            .collect(),
    };
    let tracked = owner
        .known_paths(limits.admission)
        .await
        .map_err(failure_of)?;
    let mut known = tracked.clone();
    known.extend(working_files(&view.registered_root));
    if let Some(refusal) = conflict(&entries, name, &patterns, &known) {
        return Err(refusal);
    }
    let matcher = crate::compartment_paths::PathMatcher::new(&patterns).map_err(value_failure)?;
    let mut matched = Vec::new();
    for path in &tracked {
        if matcher.first_match(path).map_err(value_failure)?.is_some() {
            matched.push(path.clone());
        }
    }
    let written = write_native(&mut owner, &view.repository_id, &project, name, &patterns).await;
    // Another run can take the name or a pattern between the check above and the write,
    // which then refuses. The compartments are read again, so that such a run gets the
    // same refusal as a run that comes after it.
    let again = owner.compartments(limits.admission).await.ok();
    let id = settle(written, again, name, &patterns, &known)?;
    Ok(Made {
        id,
        patterns,
        held,
        tracked: matched,
    })
}

/// Write a new native compartment with the role `agentic`, in one transaction.
///
/// The transaction writes a private artifact entity of the project, its `compartment`
/// declaration, the record carrier and the `g_compartment` row. The ticket holds the
/// patterns in its J field `gossil_paths`. The write refuses a name that a registry entry
/// holds, and an overlap with another compartment by its patterns or by a tracked path.
/// # Arguments
/// * `owner` - The open repository.
/// * `repository_id` - The ID of the repository.
/// * `project` - The Gest ID of the bound project.
/// * `name` - The name.
/// * `patterns` - The patterns, a list that [`check_list`] accepts.
/// # Returns
/// The registry ID.
/// # Errors
/// Refuses a login that is not UTF-8, a value that an encoder refuses, and the refusals of
/// the write.
pub(crate) async fn write_native(
    owner: &mut crate::storage::LocalOwnerRepository,
    repository_id: &str,
    project: &str,
    name: &str,
    patterns: &[String],
) -> Result<String, IssueFailure> {
    let limits = crate::product::issue::limits();
    let login = crate::product::issue::login()?;
    let now = crate::product::issue::creation("compartment new")?;
    let id = crate::gest_model::primitives::Id::new().to_string();
    let declaration = Record::Compartment(CompartmentDeclaration {
        registry: EntityId {
            key: id.clone(),
            repository_id: repository_id.to_owned(),
            ticket_uuid: now.ticket_id.clone(),
        },
        backend: Backend::Native,
        role: Role::Agentic,
        object_format: None,
        anchor_commits: Vec::new(),
    });
    let payload = crate::change_record::encode_checked(&declaration).map_err(value_failure)?;
    let hash = crate::change_record::payload_hash(&payload);
    let artifact = crate::gest_artifact_values::artifact_from_values(
        crate::gest_artifact_values::ArtifactValueInputs {
            gest_id: serde_json::json!(id),
            project_id: serde_json::json!(project),
            title: serde_json::json!(name),
            body: serde_json::json!(""),
            metadata: serde_json::json!({}),
            archived_at: serde_json::Value::Null,
            created_at: now.stamp.clone(),
            updated_at: now.stamp,
        },
    )
    .map_err(value_failure)?;
    let creation = crate::gest_ticket::compartment_creation_bytes(
        &artifact,
        &hash,
        patterns,
        now.ticket_id.as_bytes(),
        login.as_bytes(),
        now.date,
        limits.admission.parser.input_bytes,
    )
    .map_err(value_failure)?;
    let written = owner
        .write_private_records(
            PrivateRecordWrite {
                entities: &[creation],
                records: &[declaration],
                date: now.date,
                user: &login,
                locations: &[],
                defaults: &[],
            },
            limits,
        )
        .await;
    written.map(|_| id).map_err(failure_of)
}

/// What `compartment edit` did.
#[derive(Debug, PartialEq)]
struct Edited {
    /// The list before the edit.
    before: Vec<String>,
    /// The list after the edit.
    after: Vec<String>,
    /// Whether the edit wrote a change.
    written: bool,
    /// Each tracked path of the code that a new pattern matches. It stays code.
    code: Vec<String>,
    /// Each working file of this working copy that no compartment tracks, that the old
    /// list claims and the new list does not.
    freed: Vec<String>,
}

/// Find the compartment that an edit names, and its list.
/// # Arguments
/// * `entries` - The compartments of the repository.
/// * `name` - The name, exactly.
/// # Returns
/// Its list.
/// # Errors
/// Refuses an unknown name with status 78, and a compartment with no list, such as
/// `main`, `issues` or a Git compartment, with status 69.
fn edited_list(entries: &[CompartmentEntry], name: &str) -> Result<Vec<String>, IssueFailure> {
    let entry = entries.iter().find(|entry| entry.name == name).ok_or_else(|| {
        IssueFailure::new(
            78,
            format!(
                "gossil: no compartment is named {name}; gos v compartment list lists them, and gos v compartment new {name} makes one"
            ),
        )
    })?;
    entry.paths.clone().ok_or_else(|| {
        IssueFailure::new(
            69,
            format!(
                "gossil: the compartment {name} has no list of path patterns, so compartment edit cannot change it; only a compartment of gos v compartment new has one"
            ),
        )
    })
}

/// Change the path patterns of a compartment in one transaction.
/// # Arguments
/// * `repository` - The repository.
/// * `checkout` - The checkout of the current folder.
/// * `name` - The name.
/// * `change` - The change, with the list of `--paths-from` already read.
/// # Returns
/// What the command did.
/// # Errors
/// Refuses an unknown name, a compartment with no list, a change that breaks a rule of a
/// list, and the refusals of the checks and of the write.
async fn edit(
    repository: PathBuf,
    checkout: String,
    name: &str,
    change: crate::storage::PathsChange<'_>,
) -> Result<Edited, IssueFailure> {
    let (mut owner, view) = crate::vcs_open::admit_existing(repository, checkout)
        .await
        .map_err(boxed_failure)?;
    let limits = crate::product::issue::limits();
    let entries = owner
        .compartments(limits.admission)
        .await
        .map_err(failure_of)?;
    edited_list(&entries, name)?;
    let tracked = owner
        .known_paths(limits.admission)
        .await
        .map_err(failure_of)?;
    let files = working_files(&view.registered_root);
    let login = crate::product::issue::login()?;
    let now = crate::product::issue::creation("compartment edit")?;
    let edited = owner
        .edit_compartment_paths(
            crate::storage::PathsEdit {
                name,
                change,
                date: now.date,
                user: &login,
                files: &files,
            },
            limits,
        )
        .await
        .map_err(failure_of)?;
    let (before, after, written, code) = match edited {
        crate::storage::PathsEdited::Written {
            before,
            after,
            code,
        } => (before, after, true, code),
        crate::storage::PathsEdited::Unchanged(list) => (list.clone(), list, false, Vec::new()),
        crate::storage::PathsEdited::Refused(why) => {
            return Err(IssueFailure::new(78, format!("gossil: {why}")));
        }
    };
    // A freed working file is one that this compartment claimed and that no claim, of a
    // compartment or of a default pattern, holds after the edit, by the one claim rule of add.
    let lists = |list: &[String]| -> Vec<(String, String, Vec<String>)> {
        entries
            .iter()
            .filter_map(|entry| {
                let paths = if entry.name == name {
                    list.to_vec()
                } else {
                    entry.paths.clone()?
                };
                Some((entry.id.clone(), entry.name.clone(), paths))
            })
            .collect()
    };
    let old = crate::compartment_paths::Claims::with_ids(&lists(&before)).map_err(value_failure)?;
    let new = crate::compartment_paths::Claims::with_ids(&lists(&after)).map_err(value_failure)?;
    let mut freed = Vec::new();
    for path in files.iter().filter(|path| !tracked.contains(path)) {
        let was = old.named(path, false).map_err(value_failure)?;
        if was.is_some_and(|claim| claim.compartment == Some(name))
            && new.named(path, false).map_err(value_failure)?.is_none()
        {
            freed.push(path.clone());
        }
    }
    freed.sort();
    Ok(Edited {
        before,
        after,
        written,
        code,
        freed,
    })
}

/// Give the text that `compartment edit` prints.
/// # Arguments
/// * `name` - The name.
/// * `edited` - What the command did.
/// # Returns
/// Each pattern added and removed, the new list, and a note for each tracked path that
/// stays code and each working file that the edit frees.
fn edited_text(name: &str, edited: &Edited) -> String {
    if !edited.written {
        return format!(
            "NOTE: the compartment {name} already has this list of path patterns, so nothing changed\npath patterns: {}\n{}",
            edited.after.len(),
            edited
                .after
                .iter()
                .map(|pattern| format!("  {pattern}\n"))
                .collect::<String>()
        );
    }
    let mut text = format!("changed the path patterns of the compartment {name}\n");
    for pattern in edited
        .after
        .iter()
        .filter(|pattern| !edited.before.contains(pattern))
    {
        text.push_str(&format!("added: {pattern}\n"));
    }
    for pattern in edited
        .before
        .iter()
        .filter(|pattern| !edited.after.contains(pattern))
    {
        text.push_str(&format!("removed: {pattern}\n"));
    }
    text.push_str(&format!("path patterns: {}\n", edited.after.len()));
    for pattern in &edited.after {
        text.push_str(&format!("  {pattern}\n"));
    }
    for path in &edited.code {
        text.push_str(&format!(
            "NOTE: the tracked working file {path} matches a pattern of {name}; it stays on each branch that records it, and while it is a pending add, a commit refuses it\n"
        ));
    }
    for path in &edited.freed {
        text.push_str(&format!(
            "NOTE: no pattern of {name} claims the untracked working file {path} any more; gos v add can now add it to the code\n"
        ));
    }
    text
}

/// Read the compartments of a repository.
/// # Arguments
/// * `repository` - The repository.
/// # Returns
/// The compartments.
/// # Errors
/// Gives the refusals of the checks.
async fn read(repository: PathBuf) -> Result<Vec<CompartmentEntry>, IssueFailure> {
    let limits = crate::vcs_open::limits();
    let mut owner = crate::vcs_open::open_owner(&repository, limits, crate::vcs_open::Access::Read)
        .await
        .map_err(failure_of)?;
    owner.compartments(limits).await.map_err(failure_of)
}

/// Give the order of a compartment in a list: `main`, then `issues`, then the others by
/// name.
/// # Arguments
/// * `entry` - The compartment.
/// # Returns
/// The sort key.
fn order(entry: &CompartmentEntry) -> (u8, String) {
    let rank = match (entry.name.as_str(), entry.ticket.is_some()) {
        ("main", false) => 0,
        ("issues", false) => 1,
        _ => 2,
    };
    (rank, entry.name.clone())
}

/// Give the line of one compartment of `compartment list`.
/// # Arguments
/// * `entry` - The compartment.
/// # Returns
/// The name, the role, the store, the privacy and the ID, separated by tabs,
/// with a final newline.
fn line(entry: &CompartmentEntry) -> String {
    format!(
        "{}\t{}\t{}\t{}\t{}\n",
        entry.name, entry.role, entry.store, entry.privacy, entry.id
    )
}

/// Give the text of `compartment show`.
/// # Arguments
/// * `entry` - The compartment.
/// # Returns
/// One field on each line, then the patterns, each on its own line after two spaces.
fn shown(entry: &CompartmentEntry) -> String {
    let mut text = format!(
        "name: {}\nid: {}\nrole: {}\nstore: {}\nprivacy: {}\n",
        entry.name, entry.id, entry.role, entry.store, entry.privacy
    );
    if let Some(ticket) = &entry.ticket {
        text.push_str(&format!("ticket: {ticket}\n"));
    }
    match (&entry.paths, entry.name.as_str(), entry.ticket.is_some()) {
        (Some(paths), _, _) => {
            text.push_str(&format!("path patterns: {}\n", paths.len()));
            for pattern in paths {
                text.push_str(&format!("  {pattern}\n"));
            }
        }
        (None, "main", false) => {
            text.push_str(
                "path patterns: every path that no pattern of another compartment matches\n",
            );
        }
        (None, _, _) => text.push_str("path patterns: none\n"),
    }
    text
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
        Request::List { repository } => {
            let repository = crate::vcs_open::repository_of(repository).map_err(boxed_failure)?;
            let mut entries = runtime.block_on(crate::vcs_open::retry_locked(
                || read(repository.clone()),
                locked,
            ))?;
            entries.sort_by_key(order);
            Ok(entries.iter().map(line).collect())
        }
        Request::Show {
            repository,
            name,
            paths,
        } => {
            let repository = crate::vcs_open::repository_of(repository).map_err(boxed_failure)?;
            let entries = runtime.block_on(crate::vcs_open::retry_locked(
                || read(repository.clone()),
                locked,
            ))?;
            let entry = entries.iter().find(|entry| entry.name == name).ok_or_else(|| {
                IssueFailure::new(
                    78,
                    format!(
                        "gossil: no compartment is named {name}; gos v compartment list lists them, and gos v compartment new {name} makes one"
                    ),
                )
            })?;
            if !paths {
                return Ok(shown(entry));
            }
            let list = entry.paths.as_ref().ok_or_else(|| {
                IssueFailure::new(
                    69,
                    format!(
                        "gossil: the compartment {name} has no list of path patterns; only a compartment of gos v compartment new has one"
                    ),
                )
            })?;
            Ok(list.iter().map(|pattern| format!("{pattern}\n")).collect())
        }
        Request::Edit {
            repository,
            name,
            change,
        } => {
            let from = match &change {
                EditChange::Replace(file) => read_patterns(file)?,
                EditChange::Patch { .. } => Vec::new(),
            };
            let change = match &change {
                EditChange::Replace(_) => crate::storage::PathsChange::Replace(&from),
                EditChange::Patch { add, remove } => {
                    crate::storage::PathsChange::Patch { add, remove }
                }
            };
            let (repository, checkout) =
                crate::vcs_open::infer_selection(repository, None).map_err(boxed_failure)?;
            let edited = runtime.block_on(crate::vcs_open::retry_locked(
                || edit(repository.clone(), checkout.clone(), &name, change),
                locked,
            ))?;
            Ok(edited_text(&name, &edited))
        }
        Request::New {
            repository,
            name,
            patterns,
        } => {
            let given = match patterns {
                Patterns::Default => None,
                Patterns::Given(list) => Some(list),
                Patterns::From(file) => Some(read_patterns(&file)?),
            };
            let (repository, checkout) =
                crate::vcs_open::infer_selection(repository, None).map_err(boxed_failure)?;
            let made = runtime.block_on(crate::vcs_open::retry_locked(
                || {
                    new(
                        repository.clone(),
                        checkout.clone(),
                        &name,
                        given.as_deref(),
                    )
                },
                locked,
            ))?;
            Ok(made_text(&name, &made))
        }
    }
}

/// Give the text that `compartment new` prints.
/// # Arguments
/// * `name` - The name.
/// * `made` - What the command made.
/// # Returns
/// The ID and the fields, the patterns, then a note for each default pattern that another
/// compartment holds and for each tracked working file that a pattern matches.
fn made_text(name: &str, made: &Made) -> String {
    let mut text = format!(
        "made the compartment {name}: id {}, role agentic, store native, private\npath patterns: {}\n",
        made.id,
        made.patterns.len()
    );
    for pattern in &made.patterns {
        text.push_str(&format!("  {pattern}\n"));
    }
    for (pattern, owner) in &made.held {
        text.push_str(&format!(
            "NOTE: the compartment {owner} holds the pattern {pattern}, so {name} does not take it\n"
        ));
    }
    for path in &made.tracked {
        text.push_str(&format!(
            "NOTE: the tracked working file {path} matches a pattern of {name}; it stays on each branch that records it, and while it is a pending add, a commit refuses it\n"
        ));
    }
    text
}

/// Run `gos v compartment`.
/// # Arguments
/// * `args` - The arguments after `compartment`.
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

    /// Turn string slices into arguments.
    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    /// Each subcommand parses its options, and every other form is refused with status 64.
    #[test]
    fn compartment_parses_new_list_and_show() {
        assert_eq!(
            request(&args(&["new", "agent", "--path", "a/*", "--path", "b"])).unwrap(),
            Request::New {
                repository: None,
                name: "agent".into(),
                patterns: Patterns::Given(vec!["a/*".into(), "b".into()]),
            }
        );
        assert_eq!(
            request(&args(&[
                "new",
                "--role",
                "agentic",
                "agent",
                "--repository",
                "r"
            ]))
            .unwrap(),
            Request::New {
                repository: Some(PathBuf::from("r")),
                name: "agent".into(),
                patterns: Patterns::Default,
            }
        );
        assert_eq!(
            request(&args(&["new", "agent", "--paths-from", "-"])).unwrap(),
            Request::New {
                repository: None,
                name: "agent".into(),
                patterns: Patterns::From(PathBuf::from("-")),
            }
        );
        assert_eq!(
            request(&args(&["list"])).unwrap(),
            Request::List { repository: None }
        );
        assert_eq!(
            request(&args(&["show", "agent", "--paths"])).unwrap(),
            Request::Show {
                repository: None,
                name: "agent".into(),
                paths: true,
            }
        );
        assert_eq!(request(&args(&["-h"])).unwrap(), Request::Help);
        assert_eq!(request(&args(&["show", "--help"])).unwrap(), Request::Help);
        for bad in [
            &["frob"][..],
            &[][..],
            &["new"][..],
            &["show"][..],
            &["list", "x"][..],
            &["new", "main"][..],
            &["new", "issues"][..],
            &["new", "a\tb"][..],
            &["new", "a", "--role", "code"][..],
            &["new", "a", "--path", "/x"][..],
            &["new", "a", "--path", ".gossil/*"][..],
            &["new", "a", "--path", "x", "--path", "x"][..],
            &["new", "a", "--path", "x", "--paths-from", "f"][..],
            &["new", "a", "--paths-from", "f", "--paths-from", "g"][..],
            &["new", "a", "--path"][..],
            &["new", "a", "--path", ""][..],
            &["new", "a", "b"][..],
            &["show", "a", "--paths", "--paths"][..],
            &["list", "--paths"][..],
            &["show", "a", "--path", "x"][..],
        ] {
            assert_eq!(request(&args(bad)).unwrap_err().status, 64, "{bad:?}");
        }
        use std::os::unix::ffi::OsStringExt;
        let wide = vec![OsString::from("new"), OsString::from_vec(vec![0xff])];
        assert_eq!(request(&wide).unwrap_err().status, 64);
        assert!(check_name("-x").is_err());
        assert!(check_name("").is_err());
        for bad in [
            " ", "\u{3000}", " agent", "agent ", "Main", "ISSUES", "mAiN",
        ] {
            let error = check_name(bad).unwrap_err();
            assert_eq!(error.status, 64, "{bad:?}");
        }
        assert!(check_name(&"a".repeat(NAME_BYTES)).is_ok());
        assert!(
            check_name(&"a".repeat(NAME_BYTES + 1))
                .unwrap_err()
                .message
                .contains("255 bytes")
        );
        assert!(check_name("my agent").is_ok());
        assert!(check_name("mainline").is_ok());
        // Each kind word of a wikilink, in any letter case, is refused (WKL-02).
        for bad in ["task", "Point", "ARTIFACT", "change", "checkIn", "git"] {
            let error = check_name(bad).unwrap_err();
            assert_eq!(error.status, 64, "{bad:?}");
            assert!(error.message.contains("kind word"), "{}", error.message);
        }
        assert!(check_name("tasks").is_ok());
        // No link could use a name with the syntax of a wikilink as its prefix.
        for bad in ["a:b", "a|b", "a#b", "a/b", "[a", "a[[b", "a]]"] {
            let error = check_name(bad).unwrap_err();
            assert_eq!(error.status, 64, "{bad:?}");
            assert!(error.message.contains("wikilink"), "{}", error.message);
        }
        assert!(check_name("a]b[c").is_ok());
    }

    /// `edit` parses its options, and refuses each other form with status 64.
    #[test]
    fn compartment_parses_edit() {
        assert_eq!(
            request(&args(&[
                "edit",
                "agent",
                "--add-path",
                "a/*",
                "--remove-path",
                "b/*",
                "--add-path",
                "c"
            ]))
            .unwrap(),
            Request::Edit {
                repository: None,
                name: "agent".into(),
                change: EditChange::Patch {
                    add: vec!["a/*".into(), "c".into()],
                    remove: vec!["b/*".into()],
                },
            }
        );
        assert_eq!(
            request(&args(&[
                "edit",
                "agent",
                "--paths-from",
                "-",
                "--repository",
                "r"
            ]))
            .unwrap(),
            Request::Edit {
                repository: Some(PathBuf::from("r")),
                name: "agent".into(),
                change: EditChange::Replace(PathBuf::from("-")),
            }
        );
        for bad in [
            &["edit"][..],
            &["edit", "agent"][..],
            &["edit", "agent", "--path", "x"][..],
            &["edit", "agent", "--role", "agentic"][..],
            &["edit", "agent", "--add-path", "x", "--remove-path", "x"][..],
            &["edit", "agent", "--add-path", "x", "--add-path", "x"][..],
            &["edit", "agent", "--remove-path", "x", "--remove-path", "x"][..],
            &["edit", "agent", "--add-path", ".gossil/*"][..],
            &["edit", "agent", "--remove-path", "x", "--paths-from", "f"][..],
            &["new", "a", "--add-path", "x"][..],
            &["show", "a", "--remove-path", "x"][..],
        ] {
            assert_eq!(request(&args(bad)).unwrap_err().status, 64, "{bad:?}");
        }
    }

    /// The text of an edit names each pattern added and removed, the list, each tracked
    /// path that stays code and each freed working file. An edit that changes nothing
    /// says so.
    #[test]
    fn the_text_of_an_edit_names_each_change() {
        let edited = Edited {
            before: vec!["a/*".into(), "b/*".into()],
            after: vec!["a/*".into(), "c/*".into()],
            written: true,
            code: vec!["c/x".into()],
            freed: vec!["b/y".into()],
        };
        assert_eq!(
            edited_text("agent", &edited),
            "changed the path patterns of the compartment agent\nadded: c/*\nremoved: b/*\npath patterns: 2\n  a/*\n  c/*\nNOTE: the tracked working file c/x matches a pattern of agent; it stays on each branch that records it, and while it is a pending add, a commit refuses it\nNOTE: no pattern of agent claims the untracked working file b/y any more; gos v add can now add it to the code\n"
        );
        let same = Edited {
            before: vec!["a/*".into()],
            after: vec!["a/*".into()],
            written: false,
            code: Vec::new(),
            freed: Vec::new(),
        };
        assert_eq!(
            edited_text("agent", &same),
            "NOTE: the compartment agent already has this list of path patterns, so nothing changed\npath patterns: 1\n  a/*\n"
        );
        let entry = |name: &str, paths: Option<Vec<String>>| CompartmentEntry {
            name: name.into(),
            id: String::new(),
            role: "agentic".into(),
            store: "native".into(),
            privacy: "private".into(),
            ticket: None,
            paths,
        };
        let entries = [
            entry("main", None),
            entry("agent", Some(vec!["a/*".into()])),
        ];
        assert_eq!(edited_list(&entries, "agent").unwrap(), ["a/*"]);
        assert_eq!(edited_list(&entries, "main").unwrap_err().status, 69);
        assert_eq!(edited_list(&entries, "Agent").unwrap_err().status, 78);
    }

    /// A list line and the shown text name every field.
    #[test]
    fn the_lines_name_every_field() {
        let mut entry = CompartmentEntry {
            name: "issues".into(),
            id: "k".repeat(32),
            role: "issues".into(),
            store: "gest".into(),
            privacy: "private".into(),
            ticket: None,
            paths: None,
        };
        assert_eq!(
            line(&entry),
            format!("issues\tissues\tgest\tprivate\t{}\n", "k".repeat(32))
        );
        assert!(shown(&entry).contains("path patterns: none\n"));
        assert!(shown(&entry).contains("privacy: private\n"));
        entry.name = "main".into();
        assert!(shown(&entry).contains("every path that no pattern"));
        entry.paths = Some(vec!["a/*".into()]);
        entry.ticket = Some("0".repeat(40));
        let text = shown(&entry);
        assert!(text.contains("path patterns: 1\n  a/*\n"), "{text}");
        assert!(text.contains(&format!("ticket: {}\n", "0".repeat(40))));
        let made = Made {
            id: "m".repeat(32),
            patterns: vec![],
            held: vec![(".claude/*".into(), "notes".into())],
            tracked: vec!["x".into()],
        };
        let text = made_text("agent", &made);
        assert!(text.contains("path patterns: 0\n"), "{text}");
        assert!(text.contains("the compartment notes holds the pattern .claude/*"));
        assert!(text.contains("tracked working file x matches"));
    }

    /// The walk gives each working file and each symbolic link, and leaves out the folders
    /// `.gossil` and `.git` at the root.
    #[test]
    fn the_walk_leaves_out_the_folders_of_gossil_and_git() {
        let root = tempfile::tempdir().unwrap();
        for folder in [".gossil", ".git", "a/b", "a/.git"] {
            std::fs::create_dir_all(root.path().join(folder)).unwrap();
        }
        for file in [
            ".gossil/checkout.json",
            ".git/HEAD",
            "a/b/c",
            "a/.git/x",
            "top",
        ] {
            std::fs::write(root.path().join(file), b"").unwrap();
        }
        std::os::unix::fs::symlink("a", root.path().join("link")).unwrap();
        let mut found = working_files(root.path());
        found.sort();
        assert_eq!(found, ["a/.git/x", "a/b/c", "link", "top"]);
    }

    /// A missing working file of `--paths-from` gets status 74, and a bad line status 64.
    #[test]
    fn paths_from_reads_a_working_file() {
        let root = tempfile::tempdir().unwrap();
        let missing = read_patterns(&root.path().join("none")).unwrap_err();
        assert_eq!(missing.status, 74);
        let file = root.path().join("list");
        std::fs::write(&file, "# agent files\n.claude/*\n\nnotes/*\n").unwrap();
        assert_eq!(read_patterns(&file).unwrap(), [".claude/*", "notes/*"]);
        std::fs::write(&file, "a\n!b\n").unwrap();
        let bad = read_patterns(&file).unwrap_err();
        assert_eq!(bad.status, 64);
        assert!(bad.message.contains("line 2"), "{}", bad.message);
        std::fs::write(&file, [0xff]).unwrap();
        assert_eq!(read_patterns(&file).unwrap_err().status, 64);
    }

    /// A value of an option that is not UTF-8 is refused, help prints the usage, and a
    /// failure of an encoder exits 74.
    #[test]
    fn values_help_and_encoder_failures() {
        use std::os::unix::ffi::OsStringExt;
        let bad = vec![
            OsString::from("new"),
            OsString::from("a"),
            OsString::from("--path"),
            OsString::from_vec(vec![0xff]),
        ];
        let refused = request(&bad).unwrap_err();
        assert_eq!(refused.status, 64);
        assert!(
            refused.message.contains("--path must be UTF-8"),
            "{}",
            refused.message
        );
        assert_eq!(execute(Request::Help).unwrap(), format!("{USAGE}\n"));
        assert_eq!(value_failure("x").status, 74);
        let many: Vec<String> = (0..=65_536).map(|index| format!("p{index}")).collect();
        let entry = CompartmentEntry {
            name: "big".into(),
            id: String::new(),
            role: "agentic".into(),
            store: "native".into(),
            privacy: "private".into(),
            ticket: None,
            paths: Some(many),
        };
        let refused = conflict(&[entry], "new", &["a/*".to_owned()], &[]).unwrap();
        assert_eq!(refused.status, 74);
    }

    /// A refusal of the write that a later read explains becomes that refusal, and a lock
    /// timeout and an unexplained refusal stay as they are.
    #[test]
    fn a_refused_write_takes_the_refusal_of_a_later_run() {
        let taken = CompartmentEntry {
            name: "agent".into(),
            id: String::new(),
            role: "agentic".into(),
            store: "native".into(),
            privacy: "private".into(),
            ticket: None,
            paths: Some(vec!["a/*".into()]),
        };
        let patterns = ["b/*".to_owned()];
        assert!(settle(Ok("x".into()), None, "agent", &patterns, &[]).is_ok());
        let storage = || IssueFailure::new(74, "gossil: two registry entries have the label agent");
        let refused = settle(
            Err(storage()),
            Some(vec![taken.clone()]),
            "agent",
            &patterns,
            &[],
        );
        let refused = refused.unwrap_err();
        assert_eq!(refused.status, 78);
        assert!(
            refused.message.contains("already exists"),
            "{}",
            refused.message
        );
        let refused = settle(Err(storage()), None, "agent", &patterns, &[]).unwrap_err();
        assert_eq!(refused.status, 74);
        let mut locked = storage();
        locked.locked = true;
        let refused = settle(Err(locked), Some(vec![taken]), "agent", &patterns, &[]);
        assert!(refused.unwrap_err().locked);
    }

    /// The walk leaves out a name that is not UTF-8 and a folder that it cannot read.
    #[test]
    fn the_walk_leaves_out_what_it_cannot_name_or_read() {
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join(std::ffi::OsStr::from_bytes(&[0xff])), b"").unwrap();
        let shut = root.path().join("shut");
        std::fs::create_dir(&shut).unwrap();
        std::fs::write(shut.join("inside"), b"").unwrap();
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000)).unwrap();
        let found = working_files(root.path());
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o700)).unwrap();
        // A superuser reads every folder, so only the name is certain there.
        assert!(
            !found.iter().any(|path| path.contains('\u{fffd}')),
            "{found:?}"
        );
        assert!(found.len() <= 1, "{found:?}");
    }

    /// A working file of `--paths-from` over 4 MiB is refused.
    #[test]
    fn paths_from_refuses_a_long_working_file() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("long");
        std::fs::write(&file, vec![b'a'; (PATHS_FROM_BYTES + 1) as usize]).unwrap();
        let refused = read_patterns(&file).unwrap_err();
        assert_eq!(refused.status, 64);
        assert!(
            refused.message.contains("longer than 4 MiB"),
            "{}",
            refused.message
        );
    }

    /// A new name that differs from an existing one only in letter case is refused, with
    /// the name that exists.
    #[test]
    fn a_name_that_differs_only_in_case_exists_already() {
        let entry = CompartmentEntry {
            name: "Agent".into(),
            id: String::new(),
            role: "agentic".into(),
            store: "native".into(),
            privacy: "private".into(),
            ticket: None,
            paths: Some(vec!["a/*".into()]),
        };
        let refused = conflict(&[entry], "agent", &["b/*".to_owned()], &[]).unwrap();
        assert_eq!(refused.status, 78);
        assert!(
            refused.message.contains("compartment Agent already exists"),
            "{}",
            refused.message
        );
    }
}
