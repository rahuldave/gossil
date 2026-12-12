//! Register a Git repository in the source registry with `source add`, and list the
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
//! the label, the backend, the object format and the root of each location, separated by
//! tabs.
//!
//! Both take `--repository REPO`, or the repository of the checkout of the current
//! folder. `source add` needs a checkout with a bound Gest project. The exit status is
//! 64 for a usage error, or for a label or a root that holds a control character. It is
//! 69 for an unsupported Git repository or backend, and 74 for an I/O or storage failure,
//! such as a row that `source list` refuses. It is 78 for a missing project, a registered
//! root, anchor or label, and a repository that no command can use, such as one of an
//! older catalog.
//!
//! ## Recommendations
//! Keep the usage in step with the help table, and the printed lines in step with the
//! user guide.
use crate::change_record::{Backend, CompartmentDeclaration, EntityId, Record, Role};
use crate::git_reader::{GitReadError, GitRepository};
use crate::product::issue::{IssueFailure, NOT_BOUND};
use crate::storage::{DefaultLocation, PrivateRecordWrite, SourceEntry, SourceLocation, to_hex};
use std::{ffi::OsString, io::Write, os::unix::ffi::OsStrExt, path::PathBuf};

/// The usage of `source`.
pub(crate) const USAGE: &str = "Usage: gossil vcs source add --backend git --path PATH [--label TEXT] [--repository REPO]\n       gossil vcs source list [--repository REPO]";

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
    /// List the entries.
    List {
        /// The repository, or `None` for the repository of the current checkout.
        repository: Option<PathBuf>,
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

/// Parse the arguments of `source`.
/// # Arguments
/// * `args` - The arguments after `source`.
/// # Returns
/// The request.
/// # Errors
/// Refuses a missing or unknown subcommand, an unknown or repeated option, a missing
/// value, a missing `--backend` or `--path`, and an argument that is not UTF-8, with
/// status 64. Refuses a backend other than `git` with status 69.
fn request(args: &[OsString]) -> Result<Request, IssueFailure> {
    let mut args = args.iter();
    let add = match args.next().and_then(|arg| arg.to_str()) {
        Some("add") => true,
        Some("list") => false,
        Some("--help" | "-h") => return Ok(Request::Help),
        _ => return Err(usage("source needs the subcommand add or list")),
    };
    let (mut repository, mut path, mut label, mut backend) = (None, None, None, None);
    while let Some(arg) = args.next() {
        let name = arg
            .to_str()
            .ok_or_else(|| usage("source arguments must be UTF-8"))?;
        if matches!(name, "--help" | "-h") {
            return Ok(Request::Help);
        }
        let slot = match name {
            "--repository" => &mut repository,
            "--path" if add => &mut path,
            "--label" if add => &mut label,
            "--backend" if add => &mut backend,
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
    let repository = repository.map(PathBuf::from);
    if !add {
        return Ok(Request::List { repository });
    }
    match backend.as_ref().map(|backend| backend.to_str()) {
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
    let path = path.ok_or_else(|| usage("source add needs --path PATH"))?;
    let label = match label {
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
/// * `error` - The refusal.
/// # Returns
/// Status 69 for a repository shape that the reader does not support, such as a shallow
/// clone, a bare repository, the reftable format or a missing object of a partial clone.
/// Status 74 for an I/O failure, and 78 for a path that is no worktree or a repository with
/// no commit.
fn git_failure(error: &GitReadError) -> IssueFailure {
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
        format!("gossil: source add refuses the Git repository: {error}"),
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
        .map_err(|error| git_failure(&error))?;
    let anchors = git
        .anchor_commits(crate::git_reader::ANCHOR_WALK_LIMIT)
        .map_err(|error| git_failure(&error))?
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
                    "gossil: the registry entry {} ({}) already holds the anchor commit {anchor}, so {} is a clone or a worktree of the same Git repository; this build registers one location for each entry",
                    entry.registry_id,
                    entry.label,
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

/// Give the line of one entry of `source list`.
/// # Arguments
/// * `entry` - The entry.
/// # Returns
/// The registry ID, the label, the backend, the object format or `-`, and the root of
/// each location, separated by tabs, with a final newline.
fn line(entry: &SourceEntry) -> String {
    let mut fields = vec![
        entry.registry_id.clone(),
        entry.label.clone(),
        entry.backend.clone(),
        entry.object_format.clone().unwrap_or_else(|| "-".into()),
    ];
    for location in &entry.locations {
        let root = location.root_path().map_or_else(
            || location.root_path_hex.clone(),
            |root| root.display().to_string(),
        );
        fields.push(root);
    }
    format!("{}\n", fields.join("\t"))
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
            let failure = git_failure(&error);
            assert_eq!(failure.status, 69, "{error}");
            assert!(failure.message.ends_with(&error.to_string()));
        }
        assert_eq!(git_failure(&GitReadError::NotAWorktree { path }).status, 78);
    }

    /// A list line names the entry and each location, with `-` for no object format.
    #[test]
    fn a_list_line_names_each_location() {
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
            locations: vec![
                SourceLocation {
                    location_id: String::new(),
                    registry_id: String::new(),
                    root_path_hex: to_hex(b"/a"),
                    common_dir_hex: String::new(),
                    device: String::new(),
                    inode: String::new(),
                },
                SourceLocation {
                    location_id: String::new(),
                    registry_id: String::new(),
                    root_path_hex: "zz".into(),
                    common_dir_hex: String::new(),
                    device: String::new(),
                    inode: String::new(),
                },
            ],
        };
        assert_eq!(
            line(&entry),
            format!("{}\tproj\tgit\t-\t/a\tzz\n", "k".repeat(32))
        );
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
