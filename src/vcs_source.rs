//! Register a Git repository in the source registry with `source add`, add or move a
//! location of an entry with `source locate`, remove one with `source forget`, and list the
//! entries with `source list`.
//!
//! `source add --backend git --path PATH` opens the Git worktree at `PATH` read-only
//! through [`crate::git_reader`]. It finds the object format and the anchor commits, which
//! are the root commits that `HEAD` reaches (SRC-04). It then writes, in one transaction, a
//! private artifact entity, its `compartment` declaration and the record carrier. The same
//! transaction writes the `g_compartment` row and a `g_source_location` row. When the root
//! is UTF-8, it also writes the default location row of `g_git_checkout`. It writes nothing
//! under the Git directory.
//!
//! It prints the registry ID, then the lines that the user adds to `.git/info/exclude`,
//! and not to `.gitignore`, which Git commits (R2 of the compartment addressing
//! amendment). They are `.gossil/` and each pattern that claims a path. The patterns of
//! each compartment come first, then the default agent patterns that no compartment
//! holds. Gossil does not write them (decision 15). Git reads them by its own rules.
//!
//! `source list` first checks each entry through
//! [`crate::storage::LocalOwnerRepository::source_entries`]. It proves the ticket of each
//! entry, and checks the `g_compartment`, `g_source_location` and `g_git_checkout` rows
//! of the entry. It then prints one line for each entry. The line holds the registry ID,
//! the label, the backend and the object format, separated by tabs. Below it, one line for
//! each location, indented by two spaces, holds the location ID, the root, `default` or
//! `-`, and the key of the current change of the location or `-`.
//!
//! `source locate REG_ID --path PATH` opens the Git worktree at `PATH` read-only, checks
//! that it holds an anchor commit of the entry and the common Git directory of the other
//! locations, and then writes its row through
//! [`crate::storage::LocalOwnerRepository::locate_source`]. `--default` also makes it the
//! default location, and `--replace LOCATION_ID` writes the new root into a location that
//! moved, so its current change stays. `source forget REG_ID --path PATH` removes the
//! location whose root is `PATH`, its current change and a default that names its root,
//! through [`crate::storage::LocalOwnerRepository::forget_location`]. It reads no Git
//! object, and keeps the entry and every record.
//!
//! Each command takes `--repository REPO`, or the repository of the checkout of the
//! current folder. `source add` needs a checkout with a bound Gest project. The exit status
//! is 64 for a usage error, or for a label or a root that holds a control character. It is
//! 69 for an unsupported Git repository or backend, and 74 for an I/O or storage failure,
//! such as a row that `source list` refuses. It is 78 for a missing project, a registered
//! root, anchor or label, and a repository that no command can use, such as one of an older
//! catalog. It is also 78 for a worktree of another entry or another clone, and for a path
//! that is no location of the entry.
//!
//! ## Recommendations
//! Keep the usage in step with the help table, and the printed lines in step with the
//! user guide.
use crate::change_record::{Backend, CompartmentDeclaration, EntityId, Record, Role};
use crate::git_reader::{GitReadError, GitRepository};
use crate::product::issue::{IssueFailure, NOT_BOUND};
use crate::storage::{
    CompartmentEntry, DefaultLocation, PrivateRecordWrite, SourceEntry, SourceForgotten,
    SourceLocate, SourceLocated, SourceLocation, SourcePublished, to_hex,
};
use std::{
    ffi::OsString,
    io::Write,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

/// The usage of `source`.
pub(crate) const USAGE: &str = "Usage: gossil vcs source add --backend git --path PATH [--label TEXT] [--repository REPO]\n       gossil vcs source locate REG_ID --path PATH [--default] [--replace LOCATION_ID] [--repository REPO]\n       gossil vcs source forget REG_ID --path PATH [--repository REPO]\n       gossil vcs source list [--repository REPO]\n       gossil vcs source publish REG_ID [-n|--dry-run] [--repository REPO]";

/// The parsed arguments of `source`.
#[derive(Debug, PartialEq)]
enum Request {
    /// Print the usage.
    Help,
    /// Register a Git repository.
    Add {
        /// The repository, or `None` for the repository of the current checkout.
        repository: Option<PathBuf>,
        /// The Git worktree.
        path: PathBuf,
        /// The label, or `None` for the name of the worktree folder.
        label: Option<String>,
    },
    /// Add or replace a location of an entry.
    Locate {
        /// The repository, or `None` for the repository of the current checkout.
        repository: Option<PathBuf>,
        /// The registry ID of the entry.
        registry: String,
        /// The Git worktree.
        path: PathBuf,
        /// Make the location the default of the entry.
        default: bool,
        /// The ID of the location to rewrite in place, if any.
        replace: Option<String>,
    },
    /// Forget a location of an entry.
    Forget {
        /// The repository, or `None` for the repository of the current checkout.
        repository: Option<PathBuf>,
        /// The registry ID of the entry.
        registry: String,
        /// The root of the location.
        path: PathBuf,
    },
    /// List the entries.
    List {
        /// The repository, or `None` for the repository of the current checkout.
        repository: Option<PathBuf>,
    },
    /// Publish a private Git entry.
    Publish {
        /// The repository, or `None` for the repository of the current checkout.
        repository: Option<PathBuf>,
        /// The registry ID, or the name of a compartment, which the command refuses.
        registry: String,
        /// Write nothing.
        dry_run: bool,
    },
}

/// The subcommands of `source`.
#[derive(Clone, Copy, PartialEq)]
enum Sub {
    /// `add`.
    Add,
    /// `locate`.
    Locate,
    /// `forget`.
    Forget,
    /// `list`.
    List,
    /// `publish`.
    Publish,
}

/// Build a usage failure.
/// # Arguments
/// * `what` - The problem.
/// # Returns
/// The failure with status 64 and the usage.
fn usage(what: &str) -> IssueFailure {
    IssueFailure::new(64, format!("gossil: {what}\n{USAGE}"))
}

/// The options of one `source` command line, before the checks of each subcommand.
#[derive(Default)]
struct Options {
    /// `--repository`.
    repository: Option<OsString>,
    /// `--path`.
    path: Option<OsString>,
    /// `--label`.
    label: Option<OsString>,
    /// `--backend`.
    backend: Option<OsString>,
    /// `--replace`.
    replace: Option<OsString>,
    /// `--default`.
    default: bool,
    /// `-n` or `--dry-run`.
    dry_run: bool,
    /// The registry ID of `locate` and `forget`.
    registry: Option<String>,
}

/// Read the options of one subcommand.
/// # Arguments
/// * `sub` - The subcommand.
/// * `args` - The arguments after it.
/// # Returns
/// The options, or `None` for `--help`.
/// # Errors
/// Refuses an unknown or repeated option, a missing value, a second REG_ID and an argument
/// that is not UTF-8, with status 64.
fn options(
    sub: Sub,
    args: &mut std::slice::Iter<'_, OsString>,
) -> Result<Option<Options>, IssueFailure> {
    let mut found = Options::default();
    let positional = matches!(sub, Sub::Locate | Sub::Forget | Sub::Publish);
    while let Some(arg) = args.next() {
        let name = arg
            .to_str()
            .ok_or_else(|| usage("source arguments must be UTF-8"))?;
        if matches!(name, "--help" | "-h") {
            return Ok(None);
        }
        if name == "--default" && sub == Sub::Locate {
            if found.default {
                return Err(usage("--default is given twice"));
            }
            found.default = true;
            continue;
        }
        if matches!(name, "-n" | "--dry-run") && sub == Sub::Publish {
            if found.dry_run {
                return Err(usage(&format!("{name} is given twice")));
            }
            found.dry_run = true;
            continue;
        }
        if positional && !name.starts_with('-') {
            if found.registry.is_some() {
                return Err(usage(&format!("unknown source argument {name}")));
            }
            found.registry = Some(name.to_owned());
            continue;
        }
        let slot = match name {
            "--repository" => &mut found.repository,
            "--path" if !matches!(sub, Sub::List | Sub::Publish) => &mut found.path,
            "--label" if sub == Sub::Add => &mut found.label,
            "--backend" if sub == Sub::Add => &mut found.backend,
            "--replace" if sub == Sub::Locate => &mut found.replace,
            _ => return Err(usage(&format!("unknown source argument {name}"))),
        };
        if slot.is_some() {
            return Err(usage(&format!("{name} is given twice")));
        }
        let value = args
            .next()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| usage(&format!("{name} needs a value")))?;
        *slot = Some(value.clone());
    }
    Ok(Some(found))
}

/// Check a registry ID or a location ID, which is 32 letters from `[k-z]`.
/// # Arguments
/// * `what` - The name of the value, such as `REG_ID`.
/// * `value` - The value.
/// # Returns
/// The value.
/// # Errors
/// Refuses each other value with status 64.
fn letters(what: &str, value: String) -> Result<String, IssueFailure> {
    if value.len() == 32 && crate::change_record::is_letters(&value) {
        Ok(value)
    } else {
        Err(usage(&format!(
            "{what} {value} is not 32 letters from k to z; gos v source list prints each ID"
        )))
    }
}

/// Parse the arguments of `source`.
/// # Arguments
/// * `args` - The arguments after `source`.
/// # Returns
/// The request.
/// # Errors
/// Refuses a missing or unknown subcommand, an unknown or repeated option, a missing
/// value, a missing `--backend`, `--path` or REG_ID, an ID that is not 32 letters from
/// `[k-z]`, and an argument that is not UTF-8, with status 64. Refuses a backend other than
/// `git` with status 69.
fn request(args: &[OsString]) -> Result<Request, IssueFailure> {
    let mut args = args.iter();
    let sub = match args.next().and_then(|arg| arg.to_str()) {
        Some("add") => Sub::Add,
        Some("locate") => Sub::Locate,
        Some("forget") => Sub::Forget,
        Some("list") => Sub::List,
        Some("publish") => Sub::Publish,
        Some("--help" | "-h") => return Ok(Request::Help),
        _ => {
            return Err(usage(
                "source needs the subcommand add, locate, forget, list or publish",
            ));
        }
    };
    let Some(found) = options(sub, &mut args)? else {
        return Ok(Request::Help);
    };
    let repository = found.repository.map(PathBuf::from);
    let name = match sub {
        Sub::Add => "add",
        Sub::Locate => "locate",
        Sub::Forget => "forget",
        Sub::List => return Ok(Request::List { repository }),
        Sub::Publish => {
            // A name of a compartment gets the refusal of that compartment, so the ID is
            // checked against the registry and not here.
            let registry = found
                .registry
                .ok_or_else(|| usage("source publish needs REG_ID"))?;
            return Ok(Request::Publish {
                repository,
                registry,
                dry_run: found.dry_run,
            });
        }
    };
    if sub != Sub::Add {
        let registry = found
            .registry
            .ok_or_else(|| usage(&format!("source {name} needs REG_ID")))?;
        let registry = letters("REG_ID", registry)?;
        let path = PathBuf::from(
            found
                .path
                .ok_or_else(|| usage(&format!("source {name} needs --path PATH")))?,
        );
        if sub == Sub::Forget {
            return Ok(Request::Forget {
                repository,
                registry,
                path,
            });
        }
        let replace = match found.replace {
            Some(value) => Some(letters(
                "LOCATION_ID",
                value
                    .into_string()
                    .map_err(|_| usage("--replace must be UTF-8"))?,
            )?),
            None => None,
        };
        return Ok(Request::Locate {
            repository,
            registry,
            path,
            default: found.default,
            replace,
        });
    }
    match found.backend.as_ref().map(|backend| backend.to_str()) {
        Some(Some("git")) => {}
        Some(other) => {
            return Err(IssueFailure::new(
                69,
                format!(
                    "gossil: source add supports only --backend git, not {}",
                    other.unwrap_or("a value that is not UTF-8")
                ),
            ));
        }
        None => return Err(usage("source add needs --backend git")),
    }
    let path = found
        .path
        .ok_or_else(|| usage("source add needs --path PATH"))?;
    let label = match found.label {
        Some(label) => Some(
            label
                .into_string()
                .map_err(|_| usage("--label must be UTF-8"))?,
        ),
        None => None,
    };
    Ok(Request::Add {
        repository,
        path: PathBuf::from(path),
        label,
    })
}

/// Map a refusal of the Git reader to a failure.
/// # Arguments
/// * `command` - The subcommand, such as `add`.
/// * `error` - The refusal.
/// # Returns
/// Status 69 for a repository shape that the reader does not support, such as a shallow
/// clone, a bare repository, the reftable format or a missing object of a partial clone.
/// Status 74 for an I/O failure, and 78 for a path that is no worktree or a repository with
/// no commit.
fn git_failure(command: &str, error: &GitReadError) -> IssueFailure {
    let status = match error {
        GitReadError::Io { .. } => 74,
        GitReadError::Shallow { .. }
        | GitReadError::Bare { .. }
        | GitReadError::Reftable { .. }
        | GitReadError::UnsupportedObjectFormat { .. }
        | GitReadError::UnsupportedRefStorage { .. }
        | GitReadError::UnsupportedRepositoryVersion { .. }
        | GitReadError::UnsupportedExtension { .. }
        | GitReadError::ForeignWorktree { .. }
        | GitReadError::ObjectMissing { .. } => 69,
        _ => 78,
    };
    IssueFailure::new(
        status,
        format!("gossil: source {command} refuses the Git repository: {error}"),
    )
}

/// The facts of the Git worktree that `source add` registers.
struct GitFacts {
    /// The canonical root of the worktree.
    root: PathBuf,
    /// The canonical common Git directory.
    common: PathBuf,
    /// `sha1` or `sha256`.
    format: crate::change_record::ObjectFormat,
    /// The anchor commits, sorted.
    anchors: Vec<String>,
    /// The device of the root.
    device: u64,
    /// The inode of the root.
    inode: u64,
}

/// Read the facts of a Git worktree, read-only.
/// # Arguments
/// * `path` - The worktree.
/// # Returns
/// The facts.
/// # Errors
/// Gives the refusals of [`git_failure`].
fn read_git(path: &std::path::Path) -> Result<GitFacts, IssueFailure> {
    use std::os::unix::fs::MetadataExt;
    let git = GitRepository::open(path, crate::git_reader::Limits::STANDARD)
        .map_err(|error| git_failure("add", &error))?;
    let anchors = git
        .anchor_commits(crate::git_reader::ANCHOR_WALK_LIMIT)
        .map_err(|error| git_failure("add", &error))?
        .iter()
        .map(|id| id.to_hex())
        .collect();
    let format = match git.object_format() {
        crate::git_reader::ObjectFormat::Sha1 => crate::change_record::ObjectFormat::Sha1,
        crate::git_reader::ObjectFormat::Sha256 => crate::change_record::ObjectFormat::Sha256,
    };
    let meta =
        std::fs::metadata(git.worktree()).map_err(|error| IssueFailure::from_error(&error))?;
    Ok(GitFacts {
        root: git.worktree().to_path_buf(),
        common: git.common_dir().to_path_buf(),
        format,
        anchors,
        device: meta.dev(),
        inode: meta.ino(),
    })
}

/// Say which entry already holds the root, an anchor or the label of a new entry.
/// # Arguments
/// * `entries` - The entries of the repository.
/// * `facts` - The facts of the new worktree.
/// * `label` - The label of the new entry.
/// # Returns
/// The refusal that names the entry, or `None`.
fn conflict(entries: &[SourceEntry], facts: &GitFacts, label: &str) -> Option<IssueFailure> {
    let root = to_hex(facts.root.as_os_str().as_bytes());
    for entry in entries {
        if entry
            .locations
            .iter()
            .any(|location| location.root_path_hex == root)
        {
            return Some(IssueFailure::new(
                78,
                format!(
                    "gossil: the registry entry {} ({}) already holds the location {}",
                    entry.registry_id,
                    entry.label,
                    facts.root.display()
                ),
            ));
        }
        if let Some(anchor) = facts
            .anchors
            .iter()
            .find(|anchor| entry.anchors.contains(anchor))
        {
            return Some(IssueFailure::new(
                78,
                format!(
                    "gossil: the registry entry {} ({}) already holds the anchor commit {anchor}, so {} is a clone or a worktree of the same Git repository; gos v source locate {} --path {} adds a worktree of it as a location of that entry",
                    entry.registry_id,
                    entry.label,
                    facts.root.display(),
                    entry.registry_id,
                    facts.root.display()
                ),
            ));
        }
    }
    entries.iter().find(|entry| entry.label == label).map(|entry| {
        IssueFailure::new(
            78,
            format!(
                "gossil: the registry entry {} already has the label {label}, which names one compartment; give another --label",
                entry.registry_id
            ),
        )
    })
}

/// Refuse a label or a root that holds a control character, such as a tab or a newline,
/// which would break the lines of `source list`.
/// # Arguments
/// * `label` - The label of the new entry.
/// * `root` - The root of the worktree.
/// # Returns
/// Success when neither holds a control character of Unicode, such as U+0009, U+007F or
/// U+0085.
/// # Errors
/// Refuses the first that holds one, with status 64.
fn printable(label: &str, root: &std::path::Path) -> Result<(), IssueFailure> {
    let control = |text: &str| text.chars().any(char::is_control);
    if control(&root.to_string_lossy()) {
        return Err(usage(&format!(
            "the root {} holds a control character, such as a tab or a newline, which source list cannot print",
            root.display().to_string().escape_debug()
        )));
    }
    if control(label) {
        return Err(usage(&format!(
            "the label {} holds a control character, such as a tab or a newline, which source list cannot print; give another --label",
            label.escape_debug()
        )));
    }
    Ok(())
}

/// Map an error of the storage or of the runtime to a failure.
/// # Arguments
/// * `error` - The error.
/// # Returns
/// The failure of [`IssueFailure::from_error`].
fn failure_of<E: std::error::Error + 'static>(error: E) -> IssueFailure {
    IssueFailure::from_error(&error)
}

/// Map a value of `source add` that its encoder refuses to a failure.
/// # Arguments
/// * `what` - The refusal.
/// # Returns
/// The failure with status 74, which names `source add`.
fn value_failure(what: impl std::fmt::Display) -> IssueFailure {
    IssueFailure::new(74, format!("gossil: source add: {what}"))
}

/// Find the repository and the checkout of a command.
/// # Arguments
/// * `repository` - The `--repository` of the command line, if any.
/// # Returns
/// The repository and the checkout of the current folder.
/// # Errors
/// Refuses a folder that no checkout holds, with status 78.
fn selection(repository: Option<PathBuf>) -> Result<(PathBuf, String), IssueFailure> {
    crate::vcs_open::infer_selection(repository, None)
        .map_err(|error| IssueFailure::from_error(&*error))
}

/// Register the Git worktree in one transaction.
/// # Arguments
/// * `repository` - The repository.
/// * `checkout` - The checkout of the current folder.
/// * `facts` - The facts of the worktree.
/// * `label` - The label of the entry.
/// # Returns
/// The registry ID and the patterns that claim a path.
/// # Errors
/// Refuses a checkout without a bound project, a registered root or anchor, and the
/// refusals of the checks and of the write.
async fn add(
    repository: PathBuf,
    checkout: String,
    facts: &GitFacts,
    label: &str,
) -> Result<(String, Vec<String>), IssueFailure> {
    let (mut owner, view) = crate::vcs_open::admit_existing(repository, checkout)
        .await
        .map_err(|error| IssueFailure::from_error(&*error))?;
    let limits = crate::product::issue::limits();
    // The checks of open ran just before in the same process, so the bound project
    // fails to read only when another process changes the file in between.
    let project = owner
        .bound_project(&view.checkout_id, limits)
        .await
        .map_err(failure_of)?
        .ok_or_else(|| IssueFailure::new(78, NOT_BOUND))?;
    let entries = owner
        .source_entries(limits.admission)
        .await
        .map_err(failure_of)?;
    if let Some(refusal) = conflict(&entries, facts, label) {
        return Err(refusal);
    }
    let roles = owner
        .claimed_patterns(limits.admission)
        .await
        .map_err(failure_of)?;
    let login = crate::product::issue::login()?;
    let now = crate::product::issue::creation("source add")?;
    let id = crate::gest_model::primitives::Id::new().to_string();
    let declaration = Record::Compartment(CompartmentDeclaration {
        registry: EntityId {
            key: id.clone(),
            repository_id: view.repository_id.clone(),
            ticket_uuid: now.ticket_id.clone(),
        },
        backend: Backend::Git,
        role: Role::Code,
        object_format: Some(facts.format),
        anchor_commits: facts.anchors.clone(),
    });
    // The declaration, the artifact and its creation take only values that the Git
    // reader, the clock and the admitted binding gave, so each encoder accepts them.
    let payload = crate::change_record::encode_checked(&declaration).map_err(value_failure)?;
    let hash = crate::change_record::payload_hash(&payload);
    let artifact = crate::gest_artifact_values::artifact_from_values(
        crate::gest_artifact_values::ArtifactValueInputs {
            gest_id: serde_json::json!(id),
            project_id: serde_json::json!(project),
            title: serde_json::json!(label),
            body: serde_json::json!(""),
            metadata: serde_json::json!({}),
            archived_at: serde_json::Value::Null,
            created_at: now.stamp.clone(),
            updated_at: now.stamp,
        },
    )
    .map_err(value_failure)?;
    let creation = crate::gest_ticket::registry_creation_bytes(
        &artifact,
        &hash,
        now.ticket_id.as_bytes(),
        login.as_bytes(),
        now.date,
        limits.admission.parser.input_bytes,
    )
    .map_err(value_failure)?;
    let location = SourceLocation {
        location_id: crate::gest_model::primitives::Id::new().to_string(),
        registry_id: id.clone(),
        root_path_hex: to_hex(facts.root.as_os_str().as_bytes()),
        common_dir_hex: to_hex(facts.common.as_os_str().as_bytes()),
        device: facts.device.to_string(),
        inode: facts.inode.to_string(),
    };
    let defaults: Vec<DefaultLocation> = facts
        .root
        .to_str()
        .map(|path| DefaultLocation {
            registry_id: id.clone(),
            path: path.to_owned(),
        })
        .into_iter()
        .collect();
    let written = owner
        .write_private_records(
            PrivateRecordWrite {
                entities: &[creation],
                records: &[declaration],
                date: now.date,
                user: &login,
                locations: &[location],
                defaults: &defaults,
            },
            limits,
        )
        .await;
    if let Err(error) = written {
        let failure = failure_of(error);
        // Another run can register the root or an anchor between the check above and
        // the write, which then refuses. Read the entries again, so that such a run
        // gets the same refusal as a run that comes after it.
        if failure.locked {
            return Err(failure);
        }
        let entries = owner.source_entries(limits.admission).await;
        return Err(entries
            .ok()
            .and_then(|entries| conflict(&entries, facts, label))
            .unwrap_or(failure));
    }
    Ok((id, roles))
}

/// List the entries.
/// # Arguments
/// * `repository` - The repository.
/// # Returns
/// The entries.
/// # Errors
/// Gives the refusals of the checks.
async fn list(repository: PathBuf) -> Result<Vec<SourceEntry>, IssueFailure> {
    let limits = crate::vcs_open::limits();
    let mut owner = crate::vcs_open::open_owner(&repository, limits, crate::vcs_open::Access::Read)
        .await
        .map_err(failure_of)?;
    owner.source_entries(limits).await.map_err(failure_of)
}

/// Give the lines of one entry of `source list`.
/// # Arguments
/// * `entry` - The entry.
/// # Returns
/// The line of the entry: the registry ID, the label, the backend, the object format or
/// `-`, and `private` or `shared`, separated by tabs. Then one line for each location, indented by two spaces: its ID,
/// its root, `default` or `-`, and the key of its current change or `-`, separated by tabs,
/// in the order of the bytes of the roots. Each line has a final newline.
fn line(entry: &SourceEntry) -> String {
    let fields = [
        entry.registry_id.clone(),
        entry.label.clone(),
        entry.backend.clone(),
        entry.object_format.clone().unwrap_or_else(|| "-".into()),
        if entry.shared { "shared" } else { "private" }.to_owned(),
    ];
    let mut text = format!("{}\n", fields.join("\t"));
    // The location IDs are random, so the lines follow the bytes of the roots.
    let mut locations: Vec<&SourceLocation> = entry.locations.iter().collect();
    locations.sort_by_key(|location| location.root_path_hex.clone());
    for location in locations {
        let root = location.root_path().map_or_else(
            || location.root_path_hex.clone(),
            |root| root.display().to_string(),
        );
        let default = entry
            .default_path
            .as_ref()
            .is_some_and(|path| to_hex(path.as_bytes()) == location.root_path_hex);
        let current = entry
            .currents
            .iter()
            .find(|(id, _)| *id == location.location_id)
            .map_or("-", |(_, key)| key.as_str());
        text.push_str(&format!(
            "  {}\t{root}\t{}\t{current}\n",
            location.location_id,
            if default { "default" } else { "-" }
        ));
    }
    text
}

/// The facts of the Git worktree at the path of `source locate`.
struct LocationFacts {
    /// The open repository.
    git: GitRepository,
    /// The row of the location, with an empty location ID.
    row: SourceLocation,
}

/// Open the Git worktree of `source locate` read-only and read the facts of its row.
/// # Arguments
/// * `path` - The top folder of the worktree.
/// # Returns
/// The repository and the facts.
/// # Errors
/// Gives the refusals of [`git_failure`], such as a shallow clone with status 69, and a
/// root that holds a control character with status 64.
fn read_location(path: &Path) -> Result<LocationFacts, IssueFailure> {
    use std::os::unix::fs::MetadataExt;
    let git = GitRepository::open(path, crate::git_reader::Limits::STANDARD)
        .map_err(|error| git_failure("locate", &error))?;
    printable("", git.worktree())?;
    let meta =
        std::fs::metadata(git.worktree()).map_err(|error| IssueFailure::from_error(&error))?;
    let row = SourceLocation {
        location_id: String::new(),
        registry_id: String::new(),
        root_path_hex: to_hex(git.worktree().as_os_str().as_bytes()),
        common_dir_hex: to_hex(git.common_dir().as_os_str().as_bytes()),
        device: meta.dev().to_string(),
        inode: meta.ino().to_string(),
    };
    Ok(LocationFacts { git, row })
}

/// Say whether a Git repository holds one anchor commit of an entry as a commit object.
/// # Arguments
/// * `git` - The repository.
/// * `entry` - The entry.
/// # Returns
/// True when the object format is the format of the entry and one anchor is a commit there.
pub(crate) fn holds_anchor(git: &GitRepository, entry: &SourceEntry) -> bool {
    entry.object_format.as_deref() == Some(git.object_format().name())
        && entry.anchors.iter().any(|anchor| {
            crate::git_reader::GitObjectId::from_hex(git.object_format(), anchor)
                .and_then(|id| git.object_kind(&id))
                .is_ok_and(|kind| kind == crate::git_reader::ObjectKind::Commit)
        })
}

/// Find the Git entry that a registry ID names.
/// # Arguments
/// * `entries` - The entries.
/// * `registry` - The registry ID.
/// # Returns
/// The entry.
/// # Errors
/// Refuses an ID of no entry and of a native compartment, with status 78.
fn git_entry<'a>(
    entries: &'a [SourceEntry],
    registry: &str,
) -> Result<&'a SourceEntry, IssueFailure> {
    match entries.iter().find(|entry| entry.registry_id == registry) {
        Some(entry) if entry.backend == "git" => Ok(entry),
        Some(entry) => Err(IssueFailure::new(
            78,
            format!(
                "gossil: {registry} is the native compartment {}, which lives in the SQLite file and has no location",
                entry.label
            ),
        )),
        None => Err(IssueFailure::new(
            78,
            format!(
                "gossil: no registry entry has the ID {registry}; gos v source list lists them"
            ),
        )),
    }
}

/// Give the words of a location: its ID and its root.
/// # Arguments
/// * `location` - The location.
/// # Returns
/// Such as `lmno... at /home/me/web`.
fn location_words(location: &SourceLocation) -> String {
    let root = location
        .root_path()
        .map_or(location.root_path_hex.clone(), |root| {
            root.display().to_string()
        });
    format!("{} at {root}", location.location_id)
}

/// Check the facts of `source locate` against the entries, before the write.
///
/// The worktree must hold an anchor commit of the entry in its object format (SRC-T04). Its
/// root must be no root of another entry. Without `--replace`, a location of the entry at
/// the same root must hold the same facts. With `--replace`, the location ID must name a
/// location of the entry, and no other location may hold the root. Each other location of
/// the entry must share the common Git directory (SRC-09).
/// # Arguments
/// * `entries` - The entries.
/// * `entry` - The entry of REG_ID.
/// * `facts` - The row of the worktree, with its root and common Git directory as paths.
/// * `holds` - Whether the worktree holds an anchor commit of an entry, as
///   [`holds_anchor`] says.
/// * `replace` - The location ID of `--replace`, if any.
/// # Returns
/// Success when every check holds.
/// # Errors
/// Refuses the first check that fails, with status 78 and the command that helps.
fn locate_checks(
    entries: &[SourceEntry],
    entry: &SourceEntry,
    facts: (&SourceLocation, &Path, &Path),
    holds: &dyn Fn(&SourceEntry) -> bool,
    replace: Option<&str>,
) -> Result<(), IssueFailure> {
    let (row, root, common) = facts;
    let root = root.display().to_string();
    let refuse = |what: String| IssueFailure::new(78, format!("gossil: source locate: {what}"));
    if !holds(entry) {
        let other = entries
            .iter()
            .filter(|other| other.backend == "git" && other.registry_id != entry.registry_id)
            .find(|other| holds(other));
        let whose = other.map_or_else(String::new, |other| {
            format!(
                "; it is a worktree of the registry entry {} ({})",
                other.registry_id, other.label
            )
        });
        return Err(refuse(format!(
            "the Git repository at {root} holds no anchor commit of the registry entry {} ({}) in its object format {}, so it is another Git repository{whose}. Nothing was written",
            entry.registry_id,
            entry.label,
            entry.object_format.as_deref().unwrap_or("-")
        )));
    }
    for other in entries
        .iter()
        .filter(|other| other.registry_id != entry.registry_id)
    {
        if other
            .locations
            .iter()
            .any(|location| location.root_path_hex == row.root_path_hex)
        {
            return Err(refuse(format!(
                "{root} is already a location of the registry entry {} ({}); gos v source forget {} --path {root} forgets it first",
                other.registry_id, other.label, other.registry_id
            )));
        }
    }
    let same_root = entry
        .locations
        .iter()
        .find(|location| location.root_path_hex == row.root_path_hex);
    match (replace, same_root) {
        (Some(id), _)
            if !entry
                .locations
                .iter()
                .any(|location| location.location_id == id) =>
        {
            let held: Vec<String> = entry.locations.iter().map(location_words).collect();
            return Err(refuse(format!(
                "the registry entry {} has no location {id}; its locations are: {}",
                entry.registry_id,
                if held.is_empty() {
                    "none".to_owned()
                } else {
                    held.join(", ")
                }
            )));
        }
        (Some(id), Some(held)) if held.location_id != id => {
            return Err(refuse(format!(
                "{root} is already the location {} of the registry entry {}, so it cannot be the new root of the location {id}",
                held.location_id, entry.registry_id
            )));
        }
        (None, Some(held))
            if (&held.common_dir_hex, &held.device, &held.inode)
                != (&row.common_dir_hex, &row.device, &row.inode) =>
        {
            return Err(refuse(format!(
                "{root} is the location {} of the registry entry {}, which another folder or Git directory held when it was written; gos v source locate {} --path {root} --replace {} writes it again",
                held.location_id, entry.registry_id, entry.registry_id, held.location_id
            )));
        }
        _ => {}
    }
    let others: Vec<&SourceLocation> = entry
        .locations
        .iter()
        .filter(|location| Some(location.location_id.as_str()) != replace)
        .filter(|location| location.common_dir_hex != row.common_dir_hex)
        .collect();
    if !others.is_empty() {
        let held: Vec<String> = others
            .iter()
            .map(|location| location_words(location))
            .collect();
        return Err(refuse(format!(
            "the Git directory {} of {root} is not the common Git directory of the other locations of the registry entry {}: {}. The locations of one entry are worktrees of one clone, so {root} is another clone. gos v source forget {} --path ROOT forgets a location that is gone",
            common.display(),
            entry.registry_id,
            held.join(", "),
            entry.registry_id
        )));
    }
    Ok(())
}

/// What `source locate` did, with the words of its output.
struct Located {
    /// The entry.
    entry: SourceEntry,
    /// The root of the location.
    root: PathBuf,
    /// What the write did.
    done: SourceLocated,
    /// Whether the call replaced a location.
    replace: bool,
    /// The key of the current change of the location, if any.
    current: Option<String>,
    /// The note on the post-commit hook, if any.
    hook: Option<String>,
}

/// Find the post-commit hook of Gossil in the hooks folder of a common Git directory.
/// # Arguments
/// * `common_hex` - The hex of the common Git directory.
/// # Returns
/// The path of the hook when that file holds `gos v change bind --head`.
fn gossil_hook(common_hex: &str) -> Option<PathBuf> {
    use std::io::Read;
    let location = SourceLocation {
        location_id: String::new(),
        registry_id: String::new(),
        root_path_hex: common_hex.to_owned(),
        common_dir_hex: String::new(),
        device: String::new(),
        inode: String::new(),
    };
    let hook = location.root_path()?.join("hooks").join("post-commit");
    let mut bytes = Vec::new();
    std::fs::File::open(&hook)
        .ok()?
        .take(1 << 20)
        .read_to_end(&mut bytes)
        .ok()?;
    let needle = b"gos v change bind --head";
    bytes
        .windows(needle.len())
        .any(|window| window == needle)
        .then_some(hook)
}

/// Add or replace a location of an entry in one transaction.
/// # Arguments
/// * `repository` - The repository.
/// * `checkout` - The checkout of the current folder.
/// * `registry` - The registry ID.
/// * `facts` - The facts of the worktree.
/// * `options` - `--default` and the location ID of `--replace`.
/// # Returns
/// What the command did.
/// # Errors
/// Gives the refusals of [`git_entry`], [`locate_checks`] and the write.
async fn locate(
    repository: PathBuf,
    checkout: String,
    registry: &str,
    facts: &LocationFacts,
    options: (bool, Option<&str>),
) -> Result<Located, IssueFailure> {
    let (default, replace) = options;
    let (mut owner, _) = crate::vcs_open::admit_existing(repository.clone(), checkout)
        .await
        .map_err(|error| IssueFailure::from_error(&*error))?;
    let limits = crate::vcs_open::limits();
    let entries = owner.source_entries(limits).await.map_err(failure_of)?;
    let entry = git_entry(&entries, registry)?.clone();
    locate_checks(
        &entries,
        &entry,
        (&facts.row, facts.git.worktree(), facts.git.common_dir()),
        &|entry| holds_anchor(&facts.git, entry),
        replace,
    )?;
    let root = facts.git.worktree().to_path_buf();
    let path = match (default, root.to_str()) {
        (false, _) => None,
        (true, Some(path)) => Some(path),
        (true, None) => {
            return Err(IssueFailure::new(
                78,
                format!(
                    "gossil: source locate: the root {} is not UTF-8, so it cannot be the default location (SRC-10); give no --default. Nothing was written",
                    root.display()
                ),
            ));
        }
    };
    let row = SourceLocation {
        location_id: replace.map_or_else(
            || crate::gest_model::primitives::Id::new().to_string(),
            str::to_owned,
        ),
        registry_id: entry.registry_id.clone(),
        ..facts.row.clone()
    };
    let done = owner
        .locate_source(
            SourceLocate {
                location: &row,
                replace: replace.is_some(),
                default: path,
            },
            limits,
        )
        .await
        .map_err(failure_of)?;
    let current = entry
        .currents
        .iter()
        .find(|(id, _)| *id == done.location_id)
        .map(|(_, key)| key.clone());
    let held = crate::vcs_open::admitted_working_copy(&mut owner, &repository, &root)
        .await
        .ok()
        .flatten();
    let hook = gossil_hook(&row.common_dir_hex)
        .filter(|_| held.is_none())
        .map(|hook| {
            format!(
                "note: the post-commit hook at {} runs gos v change bind --head in each worktree of this Git repository, and no working copy of this repository holds {}, so it fails there; gos v open --repository {} --checkout NAME --root {} opens one\n",
                hook.display(),
                root.display(),
                repository.display(),
                root.display()
            )
        });
    Ok(Located {
        entry,
        root,
        done,
        replace: replace.is_some(),
        current,
        hook,
    })
}

/// Give the text of `source locate`.
/// # Arguments
/// * `done` - What the command did.
/// # Returns
/// The lines to print.
fn located_text(done: &Located) -> String {
    let (entry, root, id) = (&done.entry, done.root.display(), &done.done.location_id);
    let names = format!("the registry entry {} ({})", entry.registry_id, entry.label);
    let mut text = match (done.replace, done.done.written) {
        (_, false) => {
            format!("{names} already has the location {id} at {root}; nothing to write\n")
        }
        (false, true) => format!("added the location {id} at {root} to {names}\n"),
        (true, true) => format!("wrote the new root {root} into the location {id} of {names}\n"),
    };
    if done.replace {
        text.push_str(&match &done.current {
            Some(key) => format!("its current change {key} stays\n"),
            None => "it has no current change\n".to_owned(),
        });
    }
    match done.done.default_moved {
        Some(true) => text.push_str(&format!(
            "the default location of the entry is now {root}\n"
        )),
        Some(false) => text.push_str(&format!(
            "the entry has no default location now, because {root} is not UTF-8\n"
        )),
        None => {}
    }
    if done.done.default_set {
        text.push_str(&format!(
            "{root} is now the default location of the entry\n"
        ));
    }
    if let Some(hook) = &done.hook {
        text.push_str(hook);
    }
    text
}

/// What `source forget` did, with the words of its output.
struct Forgotten {
    /// The entry, before the call.
    entry: SourceEntry,
    /// The location that the call removed.
    location: SourceLocation,
    /// What the write removed beside the row.
    done: SourceForgotten,
    /// The path of the post-commit hook of Gossil in the common Git directory, if any.
    hook: Option<PathBuf>,
}

/// Fold each `.` and `..` of an absolute path by name.
/// # Arguments
/// * `path` - The path.
/// # Returns
/// The absolute form of the path with no `.` or `..`, or `None` when it has no absolute form.
fn folded(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for part in std::path::absolute(path).ok()?.components() {
        if part == std::path::Component::ParentDir {
            out.pop();
        } else {
            out.push(part);
        }
    }
    Some(out)
}

/// Find the location of an entry that PATH names.
///
/// PATH names a location when one of its forms is the root of the location. The forms are
/// the absolute form with each `.` and `..` folded by name, the canonical form, and the
/// canonical form of the folded parent with the last name, so a location whose folder is
/// gone can be forgotten. When two forms name two locations, PATH names neither.
/// # Arguments
/// * `entry` - The entry.
/// * `path` - PATH.
/// # Returns
/// The location.
/// # Errors
/// Refuses a PATH that names no location of the entry, or two, with status 78, and lists
/// them.
fn named_location<'a>(
    entry: &'a SourceEntry,
    path: &Path,
) -> Result<&'a SourceLocation, IssueFailure> {
    let mut forms = Vec::new();
    let folded = folded(path);
    forms.extend(folded.clone());
    forms.extend(std::fs::canonicalize(path).ok());
    let split = folded
        .as_ref()
        .and_then(|folded| folded.parent().zip(folded.file_name()));
    forms.extend(split.and_then(|(parent, name)| {
        std::fs::canonicalize(parent)
            .ok()
            .map(|parent| parent.join(name))
    }));
    let hexes: Vec<String> = forms
        .iter()
        .map(|form| to_hex(form.as_os_str().as_bytes()))
        .collect();
    let found: Vec<&SourceLocation> = entry
        .locations
        .iter()
        .filter(|location| hexes.contains(&location.root_path_hex))
        .collect();
    let refuse = |what: &str, held: Vec<String>| {
        IssueFailure::new(
            78,
            format!(
                "gossil: source forget: {} {what} of the registry entry {} ({}); {}: {}",
                path.display(),
                entry.registry_id,
                entry.label,
                if what == "is no location" {
                    "its locations are"
                } else {
                    "give the root of one of them"
                },
                if held.is_empty() {
                    "none".to_owned()
                } else {
                    held.join(", ")
                }
            ),
        )
    };
    match found.as_slice() {
        [one] => Ok(one),
        [] => Err(refuse(
            "is no location",
            entry.locations.iter().map(location_words).collect(),
        )),
        many => Err(refuse(
            "names two locations, by its path and by the folder that it leads to,",
            many.iter()
                .map(|location| location_words(location))
                .collect(),
        )),
    }
}

/// Forget a location of an entry in one transaction.
/// # Arguments
/// * `repository` - The repository.
/// * `checkout` - The checkout of the current folder.
/// * `registry` - The registry ID.
/// * `path` - PATH.
/// # Returns
/// What the command did.
/// # Errors
/// Gives the refusals of [`git_entry`], [`named_location`] and the write.
async fn forget(
    repository: PathBuf,
    checkout: String,
    registry: &str,
    path: &Path,
) -> Result<Forgotten, IssueFailure> {
    let (mut owner, _) = crate::vcs_open::admit_existing(repository, checkout)
        .await
        .map_err(|error| IssueFailure::from_error(&*error))?;
    let limits = crate::vcs_open::limits();
    let entries = owner.source_entries(limits).await.map_err(failure_of)?;
    let entry = git_entry(&entries, registry)?.clone();
    let location = named_location(&entry, path)?.clone();
    let done = owner
        .forget_location(registry, &location.location_id, limits)
        .await
        .map_err(failure_of)?;
    let hook = gossil_hook(&location.common_dir_hex);
    Ok(Forgotten {
        entry,
        location,
        done,
        hook,
    })
}

/// Give the text of `source forget`.
/// # Arguments
/// * `done` - What the command did.
/// # Returns
/// The lines to print.
fn forgotten_text(done: &Forgotten) -> String {
    let entry = &done.entry;
    let words = location_words(&done.location);
    let mut text = format!(
        "forgot the location {words} of the registry entry {} ({}); the entry and its records stay\n",
        entry.registry_id, entry.label
    );
    if let Some(key) = &done.done.current {
        text.push_str(&format!(
            "the change {key} is no longer the current change there; the change stays, and gos v change start or a CHANGE argument names it\n"
        ));
    }
    if done.done.was_default {
        text.push_str(&format!(
            "the entry has no default location now; gos v source locate {} --path ROOT --default sets one\n",
            entry.registry_id
        ));
    }
    let left = entry.locations.len().saturating_sub(1);
    if left == 0 {
        text.push_str(&format!(
            "the entry has no location on this machine now; gos v source locate {} --path PATH adds one\n",
            entry.registry_id
        ));
    }
    if let Some(hook) = &done.hook {
        let root = done
            .location
            .root_path()
            .map_or(done.location.root_path_hex.clone(), |root| {
                root.display().to_string()
            });
        text.push_str(&format!(
            "the post-commit hook at {} stays, since Gossil removes nothing from Git. A git commit in {root} still runs it, and its gos v change bind --head then fails with a message and leaves the commit unbound{}. Remove the hook, or its Gossil lines, to stop it\n",
            hook.display(),
            if left == 0 { "" } else { "; it still binds in the other locations of the entry" }
        ));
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
            let repository = crate::vcs_open::repository_of(repository)
                .map_err(|error| IssueFailure::from_error(&*error))?;
            let entries = runtime.block_on(crate::vcs_open::retry_locked(
                || list(repository.clone()),
                locked,
            ))?;
            // `gos v compartment list` lists the native compartments of the registry.
            Ok(entries
                .iter()
                .filter(|entry| entry.backend == "git")
                .map(line)
                .collect())
        }
        Request::Publish {
            repository,
            registry,
            dry_run,
        } => {
            let (repository, checkout) = selection(repository)?;
            let done = runtime.block_on(crate::vcs_open::retry_locked(
                || publish(repository.clone(), checkout.clone(), &registry, dry_run),
                locked,
            ))?;
            Ok(published_text(&done, dry_run))
        }
        Request::Locate {
            repository,
            registry,
            path,
            default,
            replace,
        } => {
            // The Git repository is read, and refused, before the repository is opened.
            let facts = read_location(&path)?;
            let (repository, checkout) = selection(repository)?;
            let done = runtime.block_on(crate::vcs_open::retry_locked(
                || {
                    locate(
                        repository.clone(),
                        checkout.clone(),
                        &registry,
                        &facts,
                        (default, replace.as_deref()),
                    )
                },
                locked,
            ))?;
            Ok(located_text(&done))
        }
        Request::Forget {
            repository,
            registry,
            path,
        } => {
            let (repository, checkout) = selection(repository)?;
            let done = runtime.block_on(crate::vcs_open::retry_locked(
                || forget(repository.clone(), checkout.clone(), &registry, &path),
                locked,
            ))?;
            Ok(forgotten_text(&done))
        }
        Request::Add {
            repository,
            path,
            label,
        } => {
            // The Git repository is read, and refused, before the repository is opened.
            let facts = read_git(&path)?;
            let label = match label {
                Some(label) => label,
                None => facts
                    .root
                    .file_name()
                    .and_then(|name| name.to_str())
                    .map(str::to_owned)
                    .ok_or_else(|| usage("the name of the worktree folder is not UTF-8, so source add needs --label TEXT"))?,
            };
            printable(&label, &facts.root)?;
            if crate::storage::FIXED_COMPARTMENT_NAMES
                .iter()
                .any(|fixed| fixed.eq_ignore_ascii_case(&label))
            {
                return Err(usage(&format!(
                    "{label} is the fixed name of a compartment, so give another --label"
                )));
            }
            let (repository, checkout) = selection(repository)?;
            let (id, roles) = runtime.block_on(crate::vcs_open::retry_locked(
                || add(repository.clone(), checkout.clone(), &facts, &label),
                locked,
            ))?;
            Ok(format!("{id}\n{}", exclude_lines(&roles)))
        }
    }
}

/// Give the lines that the user adds to `.git/info/exclude` (decision 15 and R2), after a
/// sentence that says why. Gossil prints them and never writes them.
/// # Arguments
/// * `patterns` - The patterns of the compartments.
/// # Returns
/// The sentence, then `.gossil/`, then each pattern, one on each line.
pub(crate) fn exclude_lines(patterns: &[String]) -> String {
    let mut text = "Add these lines to .git/info/exclude. The first keeps the files of Gossil out of Git, and the others are the patterns of the compartments. Git reads a pattern by its own rules, which differ from those of Gossil in letter case and in a * that spans a /, so check with git status that Git does not see a working file of a compartment. Do not add them to .gitignore, which Git commits:\n.gossil/\n".to_owned();
    for pattern in patterns {
        text.push_str(pattern);
        text.push('\n');
    }
    text
}

/// Find the Git entry that the argument of `source publish` names, or refuse it.
/// # Arguments
/// * `all` - Every compartment of the repository.
/// * `name` - The argument, a registry ID or the name of a compartment.
/// # Returns
/// The Git entry whose registry ID is the argument.
/// # Errors
/// Refuses `main`, `issues` and each native compartment (CMP-T23), and an ID that names no
/// entry, with status 78. Refuses the label of a Git entry, and an argument that is no ID and
/// no name, with status 64.
fn publish_target<'a>(
    all: &'a [CompartmentEntry],
    name: &str,
) -> Result<&'a CompartmentEntry, IssueFailure> {
    let by_id = all.iter().find(|entry| entry.id == name);
    let found = by_id.or_else(|| {
        all.iter()
            .find(|entry| entry.name.eq_ignore_ascii_case(name))
    });
    let Some(entry) = found else {
        return Err(if letters("REG_ID", name.to_owned()).is_ok() {
            IssueFailure::new(
                78,
                format!(
                    "gossil: no registry entry has the ID {name}; gos v source list lists them"
                ),
            )
        } else {
            usage(&format!(
                "REG_ID {name} is not 32 letters from k to z; gos v source list prints each ID"
            ))
        });
    };
    let refused = |why: String| {
        Err(IssueFailure::new(
            78,
            format!("gossil: {why}. Nothing was written"),
        ))
    };
    match (entry.store.as_str(), entry.role.as_str()) {
        ("git", _) if by_id.is_some() => Ok(entry),
        ("git", _) => Err(usage(&format!(
            "source publish takes the registry ID, and the entry {} has the ID {}",
            entry.name, entry.id
        ))),
        ("gest", _) => refused(format!(
            "{} is the compartment issues of the tasks of the project {}, and source publish publishes only the entry of a Git repository; each task stays private",
            entry.name, entry.id
        )),
        ("native", "code") if entry.ticket.is_none() => refused(
            "main is the code of this repository, whose trunk and shared branches are public already through commits, and source publish publishes only the entry of a Git repository".to_owned(),
        ),
        _ => refused(format!(
            "{} ({}) is a native compartment, whose entry is never published, because its name and its role would enter a public ticket (CMP-T23)",
            entry.name, entry.id
        )),
    }
}

/// Publish a Git entry, or check what a publish would make public.
/// # Arguments
/// * `repository` - The repository.
/// * `checkout` - The checkout of the current folder.
/// * `name` - The argument of the command.
/// * `dry_run` - Write nothing.
/// # Returns
/// What the call made public, or would make public.
/// # Errors
/// Gives the refusals of [`publish_target`], of the checks of open and of the write.
async fn publish(
    repository: PathBuf,
    checkout: String,
    name: &str,
    dry_run: bool,
) -> Result<SourcePublished, IssueFailure> {
    let admitted = if dry_run {
        crate::vcs_open::admit_existing_dry(repository, checkout).await
    } else {
        crate::vcs_open::admit_existing(repository, checkout).await
    };
    let (mut owner, _) = admitted.map_err(|error| IssueFailure::from_error(&*error))?;
    let limits = crate::vcs_open::limits();
    let all = owner.compartments(limits).await.map_err(failure_of)?;
    let entry = publish_target(&all, name)?;
    owner
        .publish_source(&entry.id, dry_run, limits)
        .await
        .map_err(failure_of)
}

/// Give the words of `source publish`.
/// # Arguments
/// * `done` - What the call made public, or would make public.
/// * `dry_run` - Whether the call wrote nothing.
/// # Returns
/// The lines: the entry, each artifact with its lines indented, the config row, what stays
/// private, and what the call did. Each line has a final newline.
fn published_text(done: &SourcePublished, dry_run: bool) -> String {
    let names = format!("the registry entry {} ({})", done.registry_id, done.label);
    if done.already {
        return format!("{names} is public already; nothing to write\n");
    }
    let mut text = if dry_run {
        format!("source publish would make these public, for {names}:\n")
    } else {
        format!("source publish made these public, for {names}:\n")
    };
    for artifact in &done.artifacts {
        text.push_str(&format!(
            "  {}, the artifact {}:\n",
            artifact.role, artifact.hash
        ));
        for line in &artifact.lines {
            text.push_str(&format!("    {line}\n"));
        }
    }
    text.push_str(&format!(
        "  the config row {}, with the value {}\n",
        done.config.0, done.config.1
    ));
    text.push_str("These stay private: each location and its root, the current change of each location, each change with its versions, points, done marks and links, each task and project, and each check-in of a compartment.\n");
    if dry_run {
        text.push_str("Dry run: nothing was written.\n");
    } else {
        text.push_str("A stock clone, pull or push now gets these artifacts. No gos command makes them private again, and each clone that holds them keeps them.\n");
    }
    text
}

/// Run `gos v source`.
/// # Arguments
/// * `args` - The arguments after `source`.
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

    /// `publish` takes one REG_ID, `-n` or `--dry-run` once, and `--repository`, and refuses
    /// `--path` and a second dry run.
    #[test]
    fn source_parses_publish() {
        let id = "k".repeat(32);
        for dry in ["-n", "--dry-run"] {
            assert_eq!(
                request(&args(&["publish", dry, &id, "--repository", "r"])).unwrap(),
                Request::Publish {
                    repository: Some(PathBuf::from("r")),
                    registry: id.clone(),
                    dry_run: true,
                }
            );
        }
        assert_eq!(
            request(&args(&["publish", "main"])).unwrap(),
            Request::Publish {
                repository: None,
                registry: "main".into(),
                dry_run: false,
            }
        );
        for bad in [
            vec!["publish"],
            vec!["publish", &id, "-n", "-n"],
            vec!["publish", &id, "--path", "p"],
            vec!["publish", &id, &id],
        ] {
            assert_eq!(request(&args(&bad)).unwrap_err().status, 64, "{bad:?}");
        }
    }

    /// Give a compartment entry of the list.
    fn compartment(name: &str, id: char, role: &str, store: &str) -> CompartmentEntry {
        CompartmentEntry {
            name: name.into(),
            id: id.to_string().repeat(32),
            role: role.into(),
            store: store.into(),
            privacy: "private".into(),
            ticket: (name != "main").then(String::new),
            paths: None,
        }
    }

    /// `publish` takes a Git entry by its ID, and refuses its label, `main`, `issues`, a
    /// native compartment, an unknown ID and an argument that is no ID, with their statuses.
    #[test]
    fn publish_target_takes_only_the_id_of_a_git_entry() {
        let all = [
            compartment("main", 'l', "code", "native"),
            compartment("issues", 'm', "issues", "gest"),
            compartment("agent", 'n', "agentic", "native"),
            compartment("web", 'o', "code", "git"),
        ];
        let web = "o".repeat(32);
        assert_eq!(publish_target(&all, &web).unwrap().name, "web");
        for (name, code, words) in [
            ("web", 64, "has the ID"),
            ("main", 78, "the code of this repository"),
            ("MAIN", 78, "the code of this repository"),
            ("issues", 78, "the compartment issues"),
            ("agent", 78, "CMP-T23"),
            (&*"n".repeat(32), 78, "CMP-T23"),
            (&*"p".repeat(32), 78, "no registry entry has the ID"),
            ("zz", 64, "is not 32 letters"),
        ] {
            let refused = publish_target(&all, name).unwrap_err();
            assert_eq!(refused.status, code, "{name}");
            assert!(
                refused.message.contains(words),
                "{name}: {}",
                refused.message
            );
        }
    }

    /// The words of `publish` for a publish, a dry run and an entry that is public already.
    #[test]
    fn published_text_lists_each_artifact() {
        let done = SourcePublished {
            registry_id: "o".repeat(32),
            label: "web".into(),
            already: false,
            artifacts: vec![crate::storage::PublishedArtifact {
                hash: "ab".into(),
                role: "the payload of the declaration".into(),
                lines: vec!["{}".into()],
            }],
            config: ("gossil-compartment:web".into(), "{}".into()),
        };
        let dry = published_text(&done, true);
        assert!(dry.starts_with("source publish would make these public, for the registry entry"));
        assert!(dry.contains("  the payload of the declaration, the artifact ab:\n    {}\n"));
        assert!(dry.contains("  the config row gossil-compartment:web, with the value {}\n"));
        assert!(dry.ends_with("Dry run: nothing was written.\n"));
        let made = published_text(&done, false);
        assert!(made.starts_with("source publish made these public"));
        assert!(made.ends_with("each clone that holds them keeps them.\n"));
        let already = SourcePublished {
            already: true,
            ..done
        };
        assert_eq!(
            published_text(&already, false),
            format!(
                "the registry entry {} (web) is public already; nothing to write\n",
                "o".repeat(32)
            )
        );
    }

    /// `add` and `list` parse their options, and every other form is refused with its status.
    #[test]
    fn source_parses_add_and_list() {
        assert_eq!(
            request(&args(&[
                "add",
                "--backend",
                "git",
                "--path",
                "p",
                "--label",
                "x",
                "--repository",
                "r"
            ]))
            .unwrap(),
            Request::Add {
                repository: Some(PathBuf::from("r")),
                path: PathBuf::from("p"),
                label: Some("x".into()),
            }
        );
        assert_eq!(
            request(&args(&["list"])).unwrap(),
            Request::List { repository: None }
        );
        assert_eq!(request(&args(&["-h"])).unwrap(), Request::Help);
        assert_eq!(request(&args(&["list", "--help"])).unwrap(), Request::Help);
        for (bad, status) in [
            (&["frob"][..], 64),
            (&[][..], 64),
            (&["add", "--path", "p"][..], 64),
            (&["add", "--backend", "git"][..], 64),
            (&["add", "--backend", "native", "--path", "p"][..], 69),
            (&["add", "--backend", "git", "--backend", "git"][..], 64),
            (&["add", "--backend"][..], 64),
            (&["add", "--backend", ""][..], 64),
            (&["list", "--path", "p"][..], 64),
        ] {
            assert_eq!(request(&args(bad)).unwrap_err().status, status, "{bad:?}");
        }
        use std::os::unix::ffi::OsStringExt;
        let wide = vec![OsString::from("add"), OsString::from_vec(vec![0xff])];
        assert_eq!(request(&wide).unwrap_err().status, 64);
        let label = vec![
            OsString::from("add"),
            OsString::from("--backend"),
            OsString::from("git"),
            OsString::from("--path"),
            OsString::from("p"),
            OsString::from("--label"),
            OsString::from_vec(vec![0xff]),
        ];
        assert_eq!(request(&label).unwrap_err().status, 64);
        let backend = vec![
            OsString::from("add"),
            OsString::from("--backend"),
            OsString::from_vec(vec![0xff]),
            OsString::from("--path"),
            OsString::from("p"),
        ];
        assert_eq!(request(&backend).unwrap_err().status, 69);
    }

    /// A Git repository that the reader does not support gets status 69, and a folder that
    /// is not a worktree gets status 78.
    #[test]
    fn git_refusals_get_their_status() {
        let path = PathBuf::from("/x");
        let id = crate::git_reader::GitObjectId::from_hex(
            crate::git_reader::ObjectFormat::Sha1,
            &"0".repeat(40),
        )
        .unwrap();
        for error in [
            GitReadError::Shallow {
                common_dir: path.clone(),
            },
            GitReadError::Bare { path: path.clone() },
            GitReadError::Reftable {
                common_dir: path.clone(),
            },
            GitReadError::UnsupportedObjectFormat {
                value: b"md5".to_vec(),
            },
            GitReadError::UnsupportedRefStorage {
                value: b"other".to_vec(),
            },
            GitReadError::UnsupportedRepositoryVersion { version: 2 },
            GitReadError::UnsupportedExtension {
                name: "other".into(),
            },
            GitReadError::ForeignWorktree {
                worktree: path.clone(),
                configured: path.clone(),
            },
            GitReadError::ObjectMissing { id },
        ] {
            let failure = git_failure("add", &error);
            assert_eq!(failure.status, 69, "{error}");
            assert!(failure.message.ends_with(&error.to_string()));
        }
        assert_eq!(
            git_failure("locate", &GitReadError::NotAWorktree { path }).status,
            78
        );
    }

    /// A list names the entry, then each location with its ID, its root, its default mark and
    /// its current change, with `-` for no object format, no default and no current change.
    #[test]
    fn a_list_line_names_each_location() {
        let location = |id: &str, root: String| SourceLocation {
            location_id: id.repeat(32),
            registry_id: String::new(),
            root_path_hex: root,
            common_dir_hex: String::new(),
            device: String::new(),
            inode: String::new(),
        };
        let entry = SourceEntry {
            registry_id: "k".repeat(32),
            label: "proj".into(),
            backend: "git".into(),
            role: "code".into(),
            paths: None,
            object_format: None,
            ticket: String::new(),
            declaration: String::new(),
            anchors: vec![],
            locations: vec![location("l", to_hex(b"/a")), location("m", "zz".into())],
            default_path: Some("/a".into()),
            currents: vec![("m".repeat(32), "n".repeat(32))],
            shared: false,
        };
        assert_eq!(
            line(&entry),
            format!(
                "{}\tproj\tgit\t-\tprivate\n  {}\t/a\tdefault\t-\n  {}\tzz\t-\t{}\n",
                "k".repeat(32),
                "l".repeat(32),
                "m".repeat(32),
                "n".repeat(32)
            )
        );
    }

    /// `locate` and `forget` parse REG_ID, `--path`, `--default` and `--replace`, and refuse
    /// each other form with status 64.
    #[test]
    fn source_parses_locate_and_forget() {
        let id = "k".repeat(32);
        let other = "m".repeat(32);
        assert_eq!(
            request(&args(&[
                "locate",
                &id,
                "--path",
                "p",
                "--default",
                "--replace",
                &other,
                "--repository",
                "r"
            ]))
            .unwrap(),
            Request::Locate {
                repository: Some(PathBuf::from("r")),
                registry: id.clone(),
                path: PathBuf::from("p"),
                default: true,
                replace: Some(other.clone()),
            }
        );
        assert_eq!(
            request(&args(&["forget", "--path", "p", &id])).unwrap(),
            Request::Forget {
                repository: None,
                registry: id.clone(),
                path: PathBuf::from("p"),
            }
        );
        assert_eq!(
            request(&args(&["locate", &id, "--path", "p"])).unwrap(),
            Request::Locate {
                repository: None,
                registry: id.clone(),
                path: PathBuf::from("p"),
                default: false,
                replace: None,
            }
        );
        assert_eq!(request(&args(&["forget", "-h"])).unwrap(), Request::Help);
        for bad in [
            &["locate", "--path", "p"][..],
            &["locate", &id][..],
            &["locate", "abc", "--path", "p"][..],
            &["locate", &id, &other, "--path", "p"][..],
            &["locate", &id, "--path", "p", "--default", "--default"][..],
            &["locate", &id, "--path", "p", "--replace", "x"][..],
            &["locate", &id, "--path", "p", "--label", "x"][..],
            &["forget", &id, "--path", "p", "--default"][..],
            &["forget", &id, "--path", "p", "--replace", &other][..],
            &["forget", &id][..],
            &["list", &id][..],
        ] {
            assert_eq!(request(&args(bad)).unwrap_err().status, 64, "{bad:?}");
        }
        use std::os::unix::ffi::OsStringExt;
        let replace = vec![
            OsString::from("locate"),
            OsString::from(&id),
            OsString::from("--path"),
            OsString::from("p"),
            OsString::from("--replace"),
            OsString::from_vec(vec![0xff]),
        ];
        assert_eq!(request(&replace).unwrap_err().status, 64);
    }

    /// Give a location of the entry `k...` with the root `/ROOT`, the common Git directory
    /// `/COMMON` and the inode 1.
    fn spot(id: char, root: &str, common: &str) -> SourceLocation {
        SourceLocation {
            location_id: id.to_string().repeat(32),
            registry_id: "k".repeat(32),
            root_path_hex: to_hex(root.as_bytes()),
            common_dir_hex: to_hex(common.as_bytes()),
            device: "1".into(),
            inode: "1".into(),
        }
    }

    /// Give a Git entry with an ID of one letter, a label and its locations.
    fn entry_of(id: char, label: &str, locations: Vec<SourceLocation>) -> SourceEntry {
        SourceEntry {
            registry_id: id.to_string().repeat(32),
            label: label.into(),
            backend: "git".into(),
            role: "code".into(),
            paths: None,
            object_format: Some("sha1".into()),
            ticket: String::new(),
            declaration: String::new(),
            anchors: vec![],
            locations,
            default_path: None,
            currents: vec![],
            shared: false,
        }
    }

    /// Each check of `locate` refuses with 78 and the command that helps, and a worktree of
    /// one clone passes.
    #[test]
    fn locate_checks_refuse_each_bad_location() {
        let web = entry_of('k', "web", vec![spot('l', "/w", "/w/.git")]);
        let lib = entry_of('m', "lib", vec![spot('n', "/lib", "/lib/.git")]);
        let entries = vec![web.clone(), lib.clone()];
        let new = spot('o', "/wt", "/w/.git");
        let (l, z) = ("l".repeat(32), "z".repeat(32));
        let check =
            |row: &SourceLocation, holds: &dyn Fn(&SourceEntry) -> bool, replace: Option<&str>| {
                locate_checks(
                    &entries,
                    &web,
                    (row, Path::new("/R"), Path::new("/C")),
                    holds,
                    replace,
                )
            };
        let web_only = |entry: &SourceEntry| entry.label == "web";
        assert!(check(&new, &web_only, None).is_ok());
        // Another repository, and one that holds the anchors of another entry.
        let none = |_: &SourceEntry| false;
        let failure = check(&new, &none, None).unwrap_err();
        assert_eq!(failure.status, 78);
        assert!(
            failure.message.contains("holds no anchor commit"),
            "{}",
            failure.message
        );
        assert!(!failure.message.contains("worktree of the registry entry"));
        let lib_only = |entry: &SourceEntry| entry.label == "lib";
        let failure = check(&new, &lib_only, None).unwrap_err();
        assert!(
            failure.message.contains(&format!(
                "it is a worktree of the registry entry {} (lib)",
                "m".repeat(32)
            )),
            "{}",
            failure.message
        );
        // A root of another entry.
        let taken = spot('o', "/lib", "/w/.git");
        let failure = check(&taken, &web_only, None).unwrap_err();
        assert!(
            failure.message.contains("source forget"),
            "{}",
            failure.message
        );
        // A replace of no location, and of a location whose root another one holds.
        let failure = check(&new, &web_only, Some(z.as_str())).unwrap_err();
        assert!(
            failure
                .message
                .contains(&format!("its locations are: {} at /w", "l".repeat(32))),
            "{}",
            failure.message
        );
        let two = entry_of(
            'k',
            "web",
            vec![spot('l', "/w", "/w/.git"), spot('p', "/wt", "/w/.git")],
        );
        let failure = locate_checks(
            &entries,
            &two,
            (&new, Path::new("/R"), Path::new("/C")),
            &web_only,
            Some(l.as_str()),
        )
        .unwrap_err();
        assert!(
            failure
                .message
                .contains("cannot be the new root of the location"),
            "{}",
            failure.message
        );
        // The same root with other facts needs --replace, and with the same facts passes.
        let mut moved = spot('o', "/w", "/w/.git");
        moved.inode = "2".into();
        let failure = check(&moved, &web_only, None).unwrap_err();
        assert!(
            failure
                .message
                .contains(&format!("--replace {}", "l".repeat(32))),
            "{}",
            failure.message
        );
        assert!(check(&spot('o', "/w", "/w/.git"), &web_only, None).is_ok());
        assert!(check(&moved, &web_only, Some(l.as_str())).is_ok());
        // Another clone of the repository has another common Git directory.
        let clone = spot('o', "/c", "/c/.git");
        let failure = check(&clone, &web_only, None).unwrap_err();
        assert!(
            failure.message.contains("is another clone"),
            "{}",
            failure.message
        );
        assert!(failure.message.contains("/C"), "{}", failure.message);
        // A replace of the only location may change the common Git directory.
        assert!(check(&clone, &web_only, Some(l.as_str())).is_ok());
        let empty = entry_of('k', "web", vec![]);
        let failure = locate_checks(
            &entries,
            &empty,
            (&new, Path::new("/R"), Path::new("/C")),
            &web_only,
            Some(l.as_str()),
        )
        .unwrap_err();
        assert!(
            failure.message.contains("its locations are: none"),
            "{}",
            failure.message
        );
    }

    /// An ID of no entry and of a native compartment is refused with 78.
    #[test]
    fn git_entry_refuses_a_native_or_unknown_id() {
        let mut native = entry_of('k', "agent", vec![]);
        native.backend = "native".into();
        let entries = vec![native, entry_of('m', "web", vec![])];
        assert_eq!(git_entry(&entries, &"m".repeat(32)).unwrap().label, "web");
        let failure = git_entry(&entries, &"k".repeat(32)).unwrap_err();
        assert_eq!(failure.status, 78);
        assert!(failure.message.contains("native compartment agent"));
        let failure = git_entry(&entries, &"z".repeat(32)).unwrap_err();
        assert!(failure.message.contains("no registry entry has the ID"));
    }

    /// PATH names a location by its canonical or its absolute form, and another PATH is
    /// refused with the list of the locations.
    #[test]
    fn forget_finds_a_location_by_its_root() {
        let temp = tempfile::tempdir().unwrap();
        let real = temp.path().canonicalize().unwrap();
        let gone = real.join("gone");
        let entry = entry_of(
            'k',
            "web",
            vec![
                spot('l', real.to_str().unwrap(), "/c"),
                spot('m', gone.to_str().unwrap(), "/c"),
            ],
        );
        assert_eq!(
            named_location(&entry, &real).unwrap().location_id,
            "l".repeat(32)
        );
        assert_eq!(
            named_location(&entry, &gone).unwrap().location_id,
            "m".repeat(32)
        );
        let failure = named_location(&entry, &real.join("other")).unwrap_err();
        assert_eq!(failure.status, 78);
        assert!(
            failure
                .message
                .contains(&format!("{} at {}", "l".repeat(32), real.display()))
        );
        let failure = named_location(&entry_of('k', "web", vec![]), &real).unwrap_err();
        assert!(failure.message.ends_with("its locations are: none"));
    }

    /// A PATH with `..` names a location whose folder is gone, and a symbolic link that
    /// stands at the root of one location and leads to another names neither.
    #[test]
    fn forget_folds_the_path_and_refuses_two_locations() {
        let temp = tempfile::tempdir().unwrap();
        let real = temp.path().canonicalize().unwrap();
        let kept = real.join("kept");
        std::fs::create_dir(&kept).unwrap();
        let gone = real.join("gone");
        let link = real.join("link");
        let entry = entry_of(
            'k',
            "web",
            vec![
                spot('l', kept.to_str().unwrap(), "/c"),
                spot('m', gone.to_str().unwrap(), "/c"),
                spot('n', link.to_str().unwrap(), "/c"),
            ],
        );
        assert_eq!(
            named_location(&entry, &kept.join("..").join("gone"))
                .unwrap()
                .location_id,
            "m".repeat(32)
        );
        assert_eq!(
            named_location(&entry, &real.join("./kept/../gone/."))
                .unwrap()
                .location_id,
            "m".repeat(32)
        );
        std::os::unix::fs::symlink(&kept, &link).unwrap();
        let failure = named_location(&entry, &link).unwrap_err();
        assert_eq!(failure.status, 78);
        assert!(
            failure.message.contains("names two locations"),
            "{}",
            failure.message
        );
        assert!(failure.message.contains(&"l".repeat(32)));
        assert!(failure.message.contains(&"n".repeat(32)));
    }

    /// The hook of Gossil is found by its bind line, and another hook or none is not.
    #[test]
    fn the_hook_of_gossil_is_found_by_its_bind_line() {
        let temp = tempfile::tempdir().unwrap();
        let common = temp.path().canonicalize().unwrap();
        let hex = to_hex(common.as_os_str().as_bytes());
        assert_eq!(gossil_hook(&hex), None);
        std::fs::create_dir(common.join("hooks")).unwrap();
        std::fs::write(common.join("hooks/post-commit"), "#!/bin/sh\nexit 0\n").unwrap();
        assert_eq!(gossil_hook(&hex), None);
        std::fs::write(
            common.join("hooks/post-commit"),
            "gos v change bind --head x\n",
        )
        .unwrap();
        assert_eq!(gossil_hook(&hex), Some(common.join("hooks/post-commit")));
        assert_eq!(gossil_hook("zz"), None);
        // A hook that cannot be read, such as a folder of that name, is not the hook.
        std::fs::remove_file(common.join("hooks/post-commit")).unwrap();
        std::fs::create_dir(common.join("hooks/post-commit")).unwrap();
        assert_eq!(gossil_hook(&hex), None);
    }

    /// The text of `locate` and `forget` says what each call did.
    #[test]
    fn locate_and_forget_print_what_they_did() {
        let entry = entry_of(
            'k',
            "web",
            vec![spot('l', "/w", "/c"), spot('m', "/t", "/c")],
        );
        let located = |written: bool,
                       replace: bool,
                       default_moved: Option<bool>,
                       current: Option<&str>| Located {
            entry: entry.clone(),
            root: PathBuf::from("/t"),
            done: SourceLocated {
                location_id: "m".repeat(32),
                written,
                default_set: !replace,
                default_moved,
            },
            replace,
            current: current.map(str::to_owned),
            hook: Some("note: hook\n".into()),
        };
        let (k, m) = ("k".repeat(32), "m".repeat(32));
        assert_eq!(
            located_text(&located(true, false, None, None)),
            format!(
                "added the location {m} at /t to the registry entry {k} (web)\n/t is now the default location of the entry\nnote: hook\n"
            )
        );
        assert_eq!(
            located_text(&located(false, false, None, None)),
            format!(
                "the registry entry {k} (web) already has the location {m} at /t; nothing to write\n/t is now the default location of the entry\nnote: hook\n"
            )
        );
        let text = located_text(&located(true, true, Some(true), Some("cur")));
        assert!(text.starts_with(&format!("wrote the new root /t into the location {m} of the registry entry {k} (web)\nits current change cur stays\nthe default location of the entry is now /t\n")), "{text}");
        let text = located_text(&located(true, true, Some(false), None));
        assert!(text.contains("it has no current change\nthe entry has no default location now, because /t is not UTF-8\n"), "{text}");
        let forgotten =
            |entry: SourceEntry, current: Option<&str>, was_default, hook: Option<&str>| {
                forgotten_text(&Forgotten {
                    location: spot('l', "/w", "/c"),
                    entry,
                    done: SourceForgotten {
                        current: current.map(str::to_owned),
                        was_default,
                    },
                    hook: hook.map(PathBuf::from),
                })
            };
        let text = forgotten(
            entry.clone(),
            Some("cur"),
            true,
            Some("/c/hooks/post-commit"),
        );
        assert!(text.starts_with(&format!("forgot the location {} at /w of the registry entry {k} (web); the entry and its records stay\nthe change cur is no longer the current change there", "l".repeat(32))), "{text}");
        assert!(
            text.contains(&format!(
                "gos v source locate {k} --path ROOT --default sets one"
            )),
            "{text}"
        );
        assert!(!text.contains("no location on this machine"), "{text}");
        assert!(
            text.contains("the post-commit hook at /c/hooks/post-commit stays"),
            "{text}"
        );
        assert!(
            text.contains("it still binds in the other locations of the entry"),
            "{text}"
        );
        let text = forgotten(
            entry_of('k', "web", vec![spot('l', "/w", "/c")]),
            None,
            false,
            Some("/h"),
        );
        assert!(text.contains("no location on this machine now"), "{text}");
        assert!(!text.contains("other locations"), "{text}");
        assert!(!text.contains("current change"), "{text}");
        let text = forgotten(
            entry_of('k', "web", vec![spot('l', "/w", "/c")]),
            None,
            false,
            None,
        );
        assert!(!text.contains("hook"), "{text}");
    }

    /// A label or a root with a tab, a newline or another control character is refused with
    /// status 64, and printable text passes.
    #[test]
    fn control_characters_are_refused() {
        let root = std::path::Path::new("/a/b c");
        assert!(printable("x <y>", root).is_ok());
        for label in ["a\tb", "a\nb", "a\u{7f}", "a\u{85}b", "a\u{9b}b"] {
            let failure = printable(label, root).unwrap_err();
            assert_eq!(failure.status, 64);
            assert!(failure.message.contains("the label"), "{}", failure.message);
        }
        let failure = printable("x", std::path::Path::new("/a\nb")).unwrap_err();
        assert_eq!(failure.status, 64);
        assert!(
            failure.message.contains("the root /a\\nb"),
            "{}",
            failure.message
        );
    }

    /// A value that an encoder refuses names `source add` with status 74, and an error
    /// of the operating system keeps the status 74 of an I/O failure.
    #[test]
    fn failures_name_their_cause() {
        let value = value_failure("too long");
        assert_eq!(value.status, 74);
        assert_eq!(value.message, "gossil: source add: too long");
        let io = failure_of(std::io::Error::other("no runtime"));
        assert_eq!(io.status, 74);
        assert_eq!(io.message, "no runtime");
        assert!(!io.locked);
    }
}
