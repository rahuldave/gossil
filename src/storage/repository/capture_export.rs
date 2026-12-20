//! Write the captured files of one NAME at one check-in C into a folder, for `gos v
//! capture export`, and list the captures of each compartment, for `gos v capture list`.
//!
//! An export is a read of the SQLite file. It runs in one read snapshot, takes no write
//! lock and writes no row. It selects one check-in C of one compartment. With no `-r` that
//! is the tip of its branch, and with `-r current` the C that the working copy shows.
//! Otherwise it is the C that `-r` names. The export then writes each file at
//! `.gossil/capture/NAME/REL` of that C to `DIR/REL`.
//!
//! Every refusal of the SQLite side comes before the first change on disk. It refuses
//! artifacts that stock Fossil added and no proof admitted, an unknown NAME, a version
//! that is no C, and a file that `gos v purge` removed or whose bytes the SQLite file
//! lacks. It also refuses two paths that one folder cannot hold, a reserved name, and a
//! path with a part `.git` or `.gossil`.
//!
//! DIR must not exist in any form, and the folder above it must exist. DIR may not lie
//! in a working copy or in a folder `.gossil`, by the one rule of `gos v capture --from`.
//!
//! The export makes a folder of its own beside DIR, with mode 0700 and a random name,
//! and writes each file into it through the descriptor-relative writer of
//! `tracking/capture/write.rs`, in a private pass. Each file is new. Before the umask,
//! each file has mode 0600, or 0700 when it is executable, and each folder has mode
//! 0700. No write follows a symbolic link. Then one rename that never replaces an entry
//! moves that folder to DIR. When the export stops at any step, it removes the folder
//! of its own through its descriptors, and leaves DIR as it was.
//!
//! ## Recommendations
//! Keep each rule of which DIR an export takes here, so that the command and its tests
//! read one list.
use super::compartment_branch::{CAPTURED, ShownCompartment};
use super::compartment_read::{ReadScope, ReadWork, read_version};
use super::recorded_history::{RecordedCommit, RecordedFile, bounded_scalar};
use super::tracking::{
    TrackingLimits, capture,
    capture::{Pass, write::Installed},
};
use super::update::Line;
use super::version_name::{self, Name};
use super::{AdmissionLimits, LocalOwnerRepository, StorageError};
use crate::storage::WriteTransaction;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Ask for one export.
pub struct CaptureExportRequest<'a> {
    /// `-r VERSION`: a hash or a hash prefix of a check-in C, `tip` or `current`, or
    /// `None` for the tip of the branch of the compartment.
    pub version: Option<&'a str>,
    /// `--as NAME`.
    pub name: &'a str,
    /// `--to DIR`, absolute or relative to the current folder.
    pub to: &'a Path,
    /// `--compartment NAME`, or `None` for the one compartment that holds the capture.
    pub compartment: Option<&'a str>,
}

/// The result of an export.
#[derive(Debug)]
pub struct CaptureExportOutcome {
    /// The name of the compartment.
    pub compartment: String,
    /// The full hash of the check-in C that the export read.
    pub version: String,
    /// The folder, with the symbolic links of the folders above it resolved.
    pub dir: PathBuf,
    /// The path below DIR of each file written, in path order.
    pub files: Vec<String>,
}

/// One capture of a compartment, as `gos v capture list` prints it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptureEntry {
    /// The NAME of the capture.
    pub name: String,
    /// The name of the compartment.
    pub compartment: String,
    /// The full hash of the C that holds the capture: the paired C of the head in Gossil
    /// alone, or the tip of the one branch of the compartment over a Git worktree.
    pub tip: String,
    /// The count of the files of the capture.
    pub files: usize,
    /// The count of those files that `gos v purge` removed.
    pub purged: usize,
}

/// Give the refusal of an export that wrote nothing.
/// # Arguments
/// * `text` - What is wrong.
/// # Returns
/// The refusal.
fn refused(text: impl std::fmt::Display) -> StorageError {
    StorageError::state(format!(
        "capture export refuses: {text}; nothing was written"
    ))
}

/// The check-in C that an export reads, with its compartment.
struct Picked {
    /// The name of the compartment, or its registry ID when no row names it.
    compartment: String,
    /// The C, whole, with its captured paths.
    commit: RecordedCommit,
}

/// Give the files of one capture in a check-in, each with its path below the capture.
/// # Arguments
/// * `files` - The files of the check-in.
/// * `name` - NAME.
/// # Returns
/// Each file and its REL, in path order.
fn capture_files<'a>(files: &'a [RecordedFile], name: &str) -> Vec<(&'a str, &'a RecordedFile)> {
    let prefix = format!("{CAPTURED}{name}/");
    files
        .iter()
        .filter_map(|file| file.path.strip_prefix(&prefix).map(|rel| (rel, file)))
        .collect()
}

/// Give the NAME of each capture in a check-in, in order.
/// # Arguments
/// * `files` - The files of the check-in.
/// # Returns
/// The names.
fn capture_names(files: &[RecordedFile]) -> BTreeSet<String> {
    files
        .iter()
        .filter_map(|file| file.path.strip_prefix(CAPTURED))
        .filter_map(|rest| rest.split_once('/').map(|(name, _)| name.to_owned()))
        .collect()
}

/// Fold a name, to compare names that a folder of a system that folds case cannot tell
/// apart.
///
/// The fold takes the upper case and then the lower case, so that `ς` and `σ` fold
/// alike.
/// # Arguments
/// * `text` - The name.
/// # Returns
/// The folded name.
fn fold(text: &str) -> String {
    text.to_uppercase().to_lowercase()
}

/// Find two paths of a capture that one folder cannot hold.
///
/// They are two files, a file and a folder, or two folders, whose folded spellings are
/// equal while the spellings differ. They are also a file and a folder of one spelling.
/// # Arguments
/// * `rels` - The paths below the capture.
/// # Returns
/// The two spellings, or `None`.
fn folded_pair(rels: &[&str]) -> Option<(String, String)> {
    // The folded name, its spelling, and whether it is a folder.
    let mut names: std::collections::BTreeMap<String, (String, bool)> =
        std::collections::BTreeMap::new();
    for rel in rels {
        // Each folder above the file, then the file.
        let ends = rel
            .match_indices('/')
            .map(|(end, _)| (end, true))
            .chain(std::iter::once((rel.len(), false)));
        for (end, folder) in ends {
            let spelled = &rel[..end];
            match names.get(&fold(spelled)) {
                Some((other, kind)) if other != spelled || *kind != folder => {
                    return Some((other.clone(), spelled.to_owned()));
                }
                Some(_) => {}
                None => {
                    names.insert(fold(spelled), (spelled.to_owned(), folder));
                }
            }
        }
    }
    None
}

/// Show a path or a name for a person, with each control character escaped, so that a
/// name cannot move the cursor of a terminal.
/// # Arguments
/// * `text` - The text.
/// # Returns
/// The text, or its escaped form when it holds a control character.
#[must_use]
pub fn shown(text: &str) -> String {
    if text.chars().any(char::is_control) {
        text.escape_debug().to_string()
    } else {
        text.to_owned()
    }
}

/// DIR, resolved into the folder above it and its last part.
struct Target {
    /// The folder above DIR, with its symbolic links resolved.
    parent: PathBuf,
    /// The last part of DIR.
    last: std::ffi::OsString,
    /// DIR, the folder above joined with the last part.
    dir: PathBuf,
}

/// Resolve DIR and refuse each DIR that an export does not take, before it changes
/// anything.
/// # Arguments
/// * `to` - DIR as given.
/// * `fence` - The working copies of the repository.
/// * `database` - The path of the SQLite file.
/// # Returns
/// DIR, resolved.
/// # Errors
/// Refuses a DIR that exists in any form, that ends in `.` or `..`, or that is `/`.
/// Also refuses a DIR whose folder above is missing or no folder, and a DIR that lies
/// in, is or holds a working copy of the repository or a folder `.gossil`. Also
/// refuses a DIR with a part `.git`, a DIR with a name that Fossil keeps for the
/// database of a checkout, and a DIR at the path of the SQLite file or of a sidecar of
/// it. Also refuses a DIR when a folder above it holds a working copy or a Fossil
/// checkout.
fn resolve_dir(
    to: &Path,
    fence: &capture::outside::Fence,
    database: &Path,
) -> Result<Target, StorageError> {
    use std::os::unix::ffi::OsStrExt;
    // `absolute` drops a last part `.`, so the path as given is read first.
    let given = to.as_os_str().as_bytes();
    let mut trimmed = given;
    while let Some(shorter) = trimmed.strip_suffix(b"/") {
        trimmed = shorter;
    }
    if trimmed == b"." || trimmed.ends_with(b"/.") {
        return Err(refused(format!(
            "--to {} names no new folder; give the path of a folder that does not exist",
            to.display()
        )));
    }
    // Only an empty path has no absolute form, and it names no new folder.
    let full = std::path::absolute(to).unwrap_or_default();
    let (Some(above), Some(std::path::Component::Normal(last))) =
        (full.parent(), full.components().next_back())
    else {
        return Err(refused(format!(
            "--to {} names no new folder; give the path of a folder that does not exist",
            full.display()
        )));
    };
    let parent = std::fs::canonicalize(above).map_err(|error| {
        refused(format!(
            "the folder {} above --to does not exist or cannot be read: {error}; export makes only the last folder of DIR",
            above.display()
        ))
    })?;
    if !parent.is_dir() {
        return Err(refused(format!("{} is not a folder", parent.display())));
    }
    let dir = parent.join(last);
    let shown_dir = dir.display();
    if let Some(reason) = capture::outside::inside_working_copy(&dir, fence) {
        return Err(refused(reason));
    }
    if dir
        .components()
        .any(|part| matches!(part, std::path::Component::Normal(name) if name.as_bytes().eq_ignore_ascii_case(b".git")))
    {
        return Err(refused(format!(
            "{shown_dir} has a part .git, where Git would read the files as its own state"
        )));
    }
    // Fossil takes a folder of these names as the database of a checkout.
    if ["_FOSSIL_", ".fslckout", ".fos"]
        .iter()
        .any(|kept| last.as_bytes().eq_ignore_ascii_case(kept.as_bytes()))
    {
        return Err(refused(format!(
            "{shown_dir} has a name that Fossil keeps for the database of a checkout"
        )));
    }
    // A folder at the path of the SQLite file or of a sidecar would stop every open. The
    // folder is compared by device and inode and the name in any letter case, so a
    // second name of the folder and a file system that folds case are caught too.
    let identity = |path: &Path| {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(path)
            .map(|meta| (meta.dev(), meta.ino()))
            .ok()
    };
    let same_folder = database
        .parent()
        .and_then(identity)
        .is_some_and(|folder| identity(&parent) == Some(folder));
    let sidecar = database.file_name().is_some_and(|name| {
        ["", "-wal", "-shm", "-journal"].iter().any(|tail| {
            let mut spelled = name.as_bytes().to_vec();
            spelled.extend_from_slice(tail.as_bytes());
            spelled.eq_ignore_ascii_case(last.as_bytes())
        })
    });
    if same_folder && sidecar {
        return Err(refused(format!(
            "{shown_dir} is the path of the SQLite file of this repository or of a sidecar of it"
        )));
    }
    for folder in dir.ancestors().skip(1) {
        if capture::holds_checkout(folder)? {
            return Err(refused(format!(
                "{} holds a working copy of a repository, a folder .gossil or a Fossil checkout, and {shown_dir} lies in it; give a path outside each working copy",
                folder.display()
            )));
        }
    }
    // Any entry at DIR counts, a symbolic link too, even one that names nothing, and a
    // lookup that fails for another reason refuses as well.
    match std::fs::symlink_metadata(&dir) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Ok(_) => {
            return Err(refused(format!(
                "{shown_dir} exists; export makes a new folder, so give a path where nothing is"
            )));
        }
        Err(error) => return Err(refused(format!("cannot look up {shown_dir}: {error}"))),
    }
    // Only these systems have a rename that never replaces an entry.
    #[cfg(not(any(all(target_os = "linux", target_env = "gnu"), target_os = "macos")))]
    return Err(refused(
        "this system has no rename that never replaces an entry, which export needs",
    ));
    Ok(Target {
        parent,
        last: last.to_owned(),
        dir,
    })
}

/// Name a temporary file of one written file in its folder, or the staging folder of an
/// export beside DIR.
/// # Arguments
/// * `rel` - The path below DIR.
/// # Returns
/// `.gossil-export-` and 16 hexadecimal digits of a hash of the process, the time and
/// the path.
fn temp_name(rel: &str) -> std::ffi::CString {
    let mut hash = crate::content_hash::Sha3_256::new();
    hash.update(b"gossil-export-temp-v1\0");
    hash.update(std::process::id().to_string().as_bytes());
    hash.update(b"\0");
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos());
    hash.update(nanos.to_string().as_bytes());
    hash.update(b"\0");
    hash.update(rel.as_bytes());
    let digest = hash.finish();
    // Hexadecimal digits hold no NUL.
    std::ffi::CString::new(format!(".gossil-export-{}", &digest[..16])).unwrap_or_default()
}

/// Give the refusal of one file of a capture that no export writes.
///
/// Such a file has a path that a check-in cannot hold, a part `.git`, `.gossil` or `.fos`
/// in any letter case, or a name that Gossil or Fossil keeps for a working copy. Or it is
/// not a regular file. Only a manifest that Gossil did not write holds most of these.
/// # Arguments
/// * `rel` - The path below the capture.
/// * `file` - The file.
/// * `name` - NAME.
/// * `tracking` - The path ceilings.
/// # Returns
/// The reason, or `None` for a file that an export writes.
fn file_refusal(
    rel: &str,
    file: &RecordedFile,
    name: &str,
    tracking: TrackingLimits,
) -> Option<String> {
    if capture::checked_name(&file.path, tracking).is_err() {
        return Some(format!("{:?} cannot be a path of a check-in", shown(rel)));
    }
    if let Some(part) = rel.split('/').find(|part| {
        [".git", ".gossil", ".fos"]
            .iter()
            .any(|kept| part.eq_ignore_ascii_case(kept))
    }) {
        return Some(format!(
            "{:?} has a part {part}, which Git, Gossil or Fossil would read as its own state, such as a command in .git/config; gos v cat --path .gossil/capture/{}/{} reads it",
            shown(rel),
            shown(name),
            shown(rel)
        ));
    }
    if super::update::reserved(rel) {
        return Some(format!(
            "{:?} has a name that Gossil or Fossil keeps for a working copy",
            shown(rel)
        ));
    }
    if !matches!(file.mode, 0 | 1) {
        return Some(format!("{:?} is no regular file", shown(rel)));
    }
    None
}

/// Give the refusal of two paths of a capture that one folder cannot hold.
/// # Arguments
/// * `one` - The first spelling.
/// * `two` - The second, equal to the first for a file and a folder of one spelling.
/// * `name` - NAME.
/// # Returns
/// The reason.
fn pair_refusal(one: &str, two: &str, name: &str) -> String {
    if one == two {
        return format!(
            "{:?} is both a file and a folder of the capture, and a folder cannot hold both",
            shown(one)
        );
    }
    format!(
        "{:?} and {:?} differ only in letter case, so a folder of a system that folds case cannot hold both; gos v cat --path .gossil/capture/{}/REL reads each",
        shown(one),
        shown(two),
        shown(name)
    )
}

/// Give the refusal of a path whose folder is a file in the staging folder.
/// # Arguments
/// * `at` - The path of the file.
/// # Returns
/// The error.
fn not_a_folder(at: String) -> StorageError {
    StorageError::state(format!("{:?} is not a folder", shown(&at)))
}

/// Turn the result of one install into the stop of the export.
///
/// A conflict is an entry of another process at the name in the staging folder.
/// # Arguments
/// * `outcome` - The result.
/// # Returns
/// Success when the file is in place.
/// # Errors
/// The conflict.
fn installed(outcome: Installed) -> Result<(), StorageError> {
    match outcome {
        Installed::Done(_) => Ok(()),
        Installed::Conflict(reason) => Err(StorageError::state(reason)),
    }
}

/// Say where and why an export stopped while it wrote.
/// # Arguments
/// * `at` - The file where it stopped, or empty for a check of its folders.
/// * `parent` - The folder above DIR.
/// * `error` - The cause.
/// # Returns
/// The words that follow `capture export stopped`.
fn stop_place(at: &str, parent: &Path, error: &StorageError) -> String {
    if at.is_empty() {
        format!(
            " when it checked that {} and its own folder were where they began: {error}",
            parent.display()
        )
    } else {
        format!(" at {:?}: {error}", shown(at))
    }
}

/// Say why the move of the staging folder to DIR did not happen.
/// # Arguments
/// * `moved` - How the move ended.
/// * `dir` - DIR.
/// # Returns
/// `None` when DIR holds the files, or the words that follow `capture export stopped`.
fn moved_reason(moved: capture::Moved, dir: &Path) -> Option<String> {
    let shown_dir = dir.display();
    match moved {
        capture::Moved::Done => None,
        capture::Moved::Appeared => Some(format!(
            ": an entry appeared at {shown_dir} during the export, and export replaces nothing"
        )),
        capture::Moved::Unsupported(error) => Some(format!(
            ": the file system of {shown_dir} cannot move a folder with no risk to replace an entry: {error}"
        )),
        capture::Moved::Failed(error) => Some(format!(
            ": cannot move its own folder to {shown_dir}: {error}"
        )),
    }
}

/// Remove the staging folder of a stopped export, and say what stays.
/// # Arguments
/// * `staging` - The staging folder.
/// # Returns
/// Nothing when it is gone, or the words that name it and its private bytes.
fn discard(staging: &capture::Staging) -> String {
    match staging.remove() {
        Ok(()) => String::new(),
        // Another process moved it, so its old path may name a folder of another.
        Err(_) if !staging.ours() => format!(
            "; another process moved its own folder {} away, so export left that folder whole, with private bytes, wherever it went",
            staging.path().display()
        ),
        Err(error) => format!(
            "; its own folder {} stays, with private bytes, because it cannot be removed ({error}); remove it",
            staging.path().display()
        ),
    }
}

impl LocalOwnerRepository {
    /// Write each captured file of one NAME at one check-in C into DIR, as the module
    /// documentation says.
    /// # Arguments
    /// * `checkout` - The admitted working copy.
    /// * `request` - The export.
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `tracking` - The path ceilings.
    /// # Returns
    /// The outcome.
    /// # Errors
    /// Refuses each state of the module documentation before any write, and names the
    /// file where a later failure stopped the export.
    #[allow(
        clippy::too_many_lines,
        reason = "one export selects, checks and writes in one read snapshot"
    )]
    pub async fn capture_export(
        &mut self,
        checkout: &str,
        request: CaptureExportRequest<'_>,
        limits: AdmissionLimits,
        tracking: TrackingLimits,
    ) -> Result<CaptureExportOutcome, StorageError> {
        super::capture_from::check_capture_name(request.name)?;
        let (content, mut work, mut parse) = super::verification::proof_ledgers(limits)?;
        let limits = AdmissionLimits {
            content,
            parser: limits.parser,
        };
        let name = request.name;
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut work)
                .await?;
            tx.require_native_checkout().await?;
            tx.check_recording_state(&self.principal, limits, &mut work)
                .await?;
            tx.read_checkout_view_budgeted(&self.principal, checkout, &mut work)
                .await?;
            // A read does not prove what stock Fossil added since the last write of
            // Gossil, so an export writes out none of it.
            if bounded_scalar(&mut tx, super::recording_admission::ARRIVED, vec![], &mut work).await? != 0 {
                return Err(refused(
                    "stock Fossil added artifacts since the last write of Gossil, and no proof admitted them; the next write of Gossil, such as gos v commit, admits them or refuses them, and export reads them after that",
                ));
            }
            let scope = tx
                .read_scope("capture export", request.compartment, &mut work)
                .await?;
            if scope == ReadScope::Code {
                return Err(refused(
                    "--compartment main names the code, which holds no capture; give the name of a compartment that gos v capture list prints",
                ));
            }
            let parts = tx
                .targeted_rows(&self.principal, checkout, limits, &mut work, &mut parse)
                .await?;
            let picked = {
                let mut read = ReadWork {
                    principal: &self.principal,
                    limits,
                    work: &mut work,
                    parse: &mut parse,
                };
                pick(&mut tx, checkout, &scope, &parts, request.version, name, &mut read).await?
            };
            let files = capture_files(&picked.commit.files, name);
            let at = format!(
                "the check-in C {} of the compartment {}",
                picked.commit.hash, picked.compartment
            );
            if files.is_empty() {
                let names = capture_names(&picked.commit.files);
                let near = names
                    .iter()
                    .find(|other| fold(other) == fold(name))
                    .map(|other| format!("; the capture {:?} differs only in letter case", shown(other)))
                    .unwrap_or_default();
                let held = if names.is_empty() {
                    "it holds no capture".to_owned()
                } else {
                    let list: Vec<String> = names.iter().map(|other| shown(other)).collect();
                    format!("it holds {}", list.join(", "))
                };
                return Err(refused(format!(
                    "{at} holds no capture {:?}; {held}{near}; gos v capture list lists the captures",
                    shown(name)
                )));
            }
            // Each check of the files comes before the first change on disk.
            let rels: Vec<&str> = files.iter().map(|(rel, _)| *rel).collect();
            for (rel, file) in &files {
                if let Some(reason) = file_refusal(rel, file, name, tracking) {
                    return Err(refused(reason));
                }
            }
            if let Some((one, two)) = folded_pair(&rels) {
                return Err(refused(pair_refusal(&one, &two, name)));
            }
            // By the rule of a purged working file (`purge_time` of `purge.rs`), export
            // names each file whose bytes `gos v purge` removed, and writes none.
            let mut purged = Vec::new();
            for (rel, file) in &files {
                if let Some(at) = tx.purge_time(file).await? {
                    purged.push(format!("{} on {at}", shown(rel)));
                }
            }
            if !purged.is_empty() {
                return Err(refused(format!(
                    "gos v purge removed {} of the capture {:?} at {at}: {}; gos v cat --path .gossil/capture/{}/REL reads each other file",
                    if purged.len() == 1 { "one file".to_owned() } else { format!("{} files", purged.len()) },
                    shown(name),
                    purged.join(", "),
                    shown(name)
                )));
            }
            let fence = super::capture_from::fence(&mut tx, &mut work).await?;
            let database = tx.tracking_database()?;
            let target = resolve_dir(request.to, &fence, &database)?;
            let protected = tx.tracking_protected_paths()?;
            let protected: Vec<&Path> = protected.iter().map(PathBuf::as_path).collect();
            let staging = capture::Staging::make(&target.parent, temp_name(&target.dir.to_string_lossy()).as_bytes())
                .map_err(|error| {
                    refused(format!(
                        "cannot make a folder of its own in {}: {error}",
                        target.parent.display()
                    ))
                })?;
            // Each file goes into the staging folder, which only this export holds. The
            // path of the file that it writes stays in `at`, and an empty `at` means the
            // folders themselves.
            let mut at = String::new();
            let wrote: Result<(), StorageError> = async {
                let pass = Pass::private(staging.root(), &protected)?;
                for (rel, file) in &files {
                    (*rel).clone_into(&mut at);
                    let bytes = tx
                        .read_recording_content_budget(&self.principal, &file.hash, &mut work)
                        .await?;
                    let parent = pass.parent_for_write(rel, true)?.map_err(not_a_folder)?;
                    let temp = temp_name(rel);
                    installed(pass.install(&parent, rel, &temp, &bytes, file.mode == 1, None)?)?;
                }
                at.clear();
                pass.finish()
            }
            .await;
            if let Err(error) = wrote {
                return Err(StorageError::state(format!(
                    "capture export stopped{}; nothing was written to {}{}",
                    stop_place(&at, &target.parent, &error),
                    target.dir.display(),
                    discard(&staging)
                )));
            }
            let outcome = CaptureExportOutcome {
                compartment: picked.compartment,
                version: picked.commit.hash,
                dir: target.dir.clone(),
                files: rels.iter().map(|rel| (*rel).to_owned()).collect(),
            };
            Ok((outcome, staging, target))
        }
        .await;
        let (outcome, staging, target) = match result {
            Ok(ready) => ready,
            Err(error) => {
                // A read rolls back no change, and the refusal is the error to give.
                let _ = tx.rollback().await;
                return Err(error);
            }
        };
        // The read closes before the move, and a failure to close drops the staging
        // folder, which removes it.
        tx.commit().await?;
        // The one step that makes DIR: a move that never replaces an entry.
        if let Some(why) =
            moved_reason(staging.move_to(target.last.as_encoded_bytes()), &target.dir)
        {
            return Err(StorageError::state(format!(
                "capture export stopped{why}; nothing was written to {}{}",
                target.dir.display(),
                discard(&staging)
            )));
        }
        Ok(outcome)
    }

    /// List the captures at the tip of each compartment, or of one.
    /// # Arguments
    /// * `checkout` - The admitted working copy.
    /// * `compartment` - `--compartment NAME`, or `None` for each compartment.
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// Each capture, by compartment name and then by NAME.
    /// # Errors
    /// Refuses `--compartment main`, an unknown compartment, a state of the compartments
    /// that the proof refuses, and the checks of each read.
    pub async fn capture_list(
        &mut self,
        checkout: &str,
        compartment: Option<&str>,
        limits: AdmissionLimits,
    ) -> Result<Vec<CaptureEntry>, StorageError> {
        let (content, mut work, mut parse) = super::verification::proof_ledgers(limits)?;
        let limits = AdmissionLimits {
            content,
            parser: limits.parser,
        };
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut work)
                .await?;
            tx.require_native_checkout().await?;
            tx.check_recording_state(&self.principal, limits, &mut work)
                .await?;
            tx.read_checkout_view_budgeted(&self.principal, checkout, &mut work)
                .await?;
            let scope = tx.read_scope("capture list", compartment, &mut work).await?;
            if scope == ReadScope::Code {
                return Err(StorageError::state(
                    "capture list --compartment main: the code holds no capture; give the name of a compartment that gos v compartment list prints",
                ));
            }
            let shown_parts = tx
                .targeted_rows(&self.principal, checkout, limits, &mut work, &mut parse)
                .await?;
            let mut entries = Vec::new();
            for part in shown_parts.iter().filter(|part| scope.covers(Some(&part.id))) {
                let Some(tip) = &part.tip else { continue };
                let commit = tx
                    .recorded_version(&self.principal, tip, limits, &mut work, &mut parse)
                    .await?;
                for name in capture_names(&commit.files) {
                    let files = capture_files(&commit.files, &name);
                    entries.push(CaptureEntry {
                        purged: files.iter().filter(|(_, file)| file.rid == 0).count(),
                        files: files.len(),
                        name,
                        compartment: part.name.clone(),
                        tip: tip.clone(),
                    });
                }
            }
            entries.sort_by(|a, b| (&a.compartment, &a.name).cmp(&(&b.compartment, &b.name)));
            Ok(entries)
        }
        .await;
        let result = tx.record(result);
        tx.commit().await?;
        result
    }
}

/// Select the check-in C of an export.
///
/// A hash or a hash prefix of `-r` names a C and its compartment. No `-r`, `tip` and
/// `current` read each compartment of the scope, at the tip of its branch or at the C that
/// the working copy shows, and take the one that holds NAME.
/// # Arguments
/// * `tx` - The read transaction.
/// * `checkout` - The working copy.
/// * `scope` - The compartments of `--compartment`.
/// * `shown_parts` - What the working copy shows of each compartment.
/// * `version` - `-r`, or `None`.
/// * `name` - NAME.
/// * `read` - The ceilings and ledgers.
/// # Returns
/// The C and its compartment.
/// # Errors
/// Refuses a version that names no C, a C of another compartment than
/// `--compartment`, NAME in two compartments, and NAME in none.
async fn pick(
    tx: &mut WriteTransaction<'_>,
    checkout: &str,
    scope: &ReadScope,
    shown_parts: &[ShownCompartment],
    version: Option<&str>,
    name: &str,
    read: &mut ReadWork<'_>,
) -> Result<Picked, StorageError> {
    let label = |id: &str| {
        shown_parts
            .iter()
            .find(|part| part.id == id)
            .map_or_else(|| id.to_owned(), |part| part.name.clone())
    };
    let not_a_c = |given: &str| {
        refused(format!(
            "-r {given:?} names no check-in C of a compartment; a capture lives in a check-in C, and gos v timeline --compartment NAME lists them; give its hash, tip or current"
        ))
    };
    let current = match version {
        None | Some("tip") => false,
        Some("current") => true,
        Some(given) => {
            version_name::not_a_task(given)?;
            if !matches!(version_name::parse(given), Ok(Name::Hash(_))) {
                return Err(not_a_c(given));
            }
            let line = Line::read(
                tx,
                read.principal,
                checkout,
                read.limits,
                read.work,
                read.parse,
            )
            .await?;
            let found = read_version(tx, &line, given, read).await?;
            let Some(owner) = found.owner else {
                return Err(not_a_c(given));
            };
            if let ReadScope::One { id, name: wanted } = scope
                && *id != owner
            {
                return Err(refused(format!(
                    "-r {given:?} names a check-in C of the compartment {}, not of {wanted}",
                    label(&owner)
                )));
            }
            return Ok(Picked {
                compartment: label(&owner),
                commit: found.commit,
            });
        }
    };
    let mut holding = Vec::new();
    let mut seen = Vec::new();
    let mut near = BTreeSet::new();
    for part in shown_parts
        .iter()
        .filter(|part| scope.covers(Some(&part.id)))
    {
        let commit = if current {
            part.whole()
        } else {
            match &part.tip {
                Some(tip) => Some(
                    tx.recorded_version(read.principal, tip, read.limits, read.work, read.parse)
                        .await?,
                ),
                None => None,
            }
        };
        let Some(commit) = commit else {
            if current && matches!(scope, ReadScope::One { .. }) {
                return Err(refused(format!(
                    "this working copy shows no check-in C of the compartment {}",
                    part.name
                )));
            }
            continue;
        };
        near.extend(
            capture_names(&commit.files)
                .into_iter()
                .filter(|other| other != name && fold(other) == fold(name)),
        );
        seen.extend(
            capture_names(&commit.files)
                .into_iter()
                .map(|other| format!("{} ({})", shown(&other), part.name)),
        );
        if !capture_files(&commit.files, name).is_empty() {
            holding.push(Picked {
                compartment: part.name.clone(),
                commit,
            });
        }
    }
    let at = if current {
        "the check-in C that this working copy shows"
    } else {
        "the tip of its branch"
    };
    match holding.len() {
        1 => Ok(holding.remove(0)),
        0 => {
            let held = if seen.is_empty() {
                "no compartment holds a capture there".to_owned()
            } else {
                format!("the captures there are {}", seen.join(", "))
            };
            let near = near
                .iter()
                .map(|other| {
                    format!(
                        "; the capture {:?} differs only in letter case",
                        shown(other)
                    )
                })
                .collect::<String>();
            Err(refused(format!(
                "no compartment holds a capture {:?} at {at}; {held}{near}; gos v capture list lists them",
                shown(name)
            )))
        }
        _ => {
            let mut names: Vec<&str> = holding
                .iter()
                .map(|picked| picked.compartment.as_str())
                .collect();
            names.sort_unstable();
            Err(refused(format!(
                "the compartments {} each hold a capture {:?} at {at}; give one with --compartment NAME",
                names.join(", "),
                shown(name)
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file of the given path.
    fn file(path: &str) -> RecordedFile {
        RecordedFile {
            path: path.to_owned(),
            hash: String::new(),
            rid: 1,
            mode: 0,
        }
    }

    /// Ceilings that each path of these tests passes.
    fn limits() -> TrackingLimits {
        TrackingLimits {
            paths: 100,
            path_bytes: 4096,
            components: 64,
            retained_bytes: 1 << 20,
            io_buffer_bytes: 1 << 16,
        }
    }

    /// Each file that no export writes has its own refusal, and a plain file has none.
    #[test]
    fn each_file_that_no_export_writes_is_named() {
        let refusal = |rel: &str, mode: i64| {
            let mut one = file(&format!(".gossil/capture/s/{rel}"));
            one.mode = mode;
            file_refusal(rel, &one, "s", limits())
        };
        assert_eq!(refusal("a/b.txt", 0), None);
        assert_eq!(refusal("run.sh", 1), None);
        assert!(
            refusal("a//b", 0)
                .unwrap()
                .contains("cannot be a path of a check-in")
        );
        assert!(
            refusal("x/.Git/config", 0)
                .unwrap()
                .contains("has a part .Git")
        );
        assert!(
            refusal("a/.GOSSIL/x", 0)
                .unwrap()
                .contains("has a part .GOSSIL")
        );
        assert!(refusal("sub/.fos", 0).unwrap().contains("has a part .fos"));
        assert!(
            refusal("sub/.FOS/x", 0)
                .unwrap()
                .contains("has a part .FOS")
        );
        assert!(
            refusal("_FOSSIL_", 0)
                .unwrap()
                .contains("keeps for a working copy")
        );
        assert!(refusal("link", 2).unwrap().contains("is no regular file"));
        assert!(pair_refusal("a", "a", "s").contains("both a file and a folder"));
        assert!(pair_refusal("A", "a", "s").contains("differ only in letter case"));
        assert!(
            not_a_folder("a".to_owned())
                .to_string()
                .contains("\"a\" is not a folder")
        );
        assert!(installed(Installed::Conflict("held".to_owned())).is_err());
    }

    /// The words of a stop name the file or the folders, and each way a move fails.
    #[test]
    fn each_stop_and_failed_move_is_named() {
        let error = StorageError::state("cause");
        assert_eq!(
            stop_place("a.txt", Path::new("/p"), &error),
            " at \"a.txt\": cause"
        );
        assert!(
            stop_place("", Path::new("/p"), &error).contains("checked that /p and its own folder")
        );
        let dir = Path::new("/p/d");
        assert_eq!(moved_reason(capture::Moved::Done, dir), None);
        assert!(
            moved_reason(capture::Moved::Appeared, dir)
                .unwrap()
                .contains("an entry appeared")
        );
        let io = || std::io::Error::from_raw_os_error(libc::ENOSYS);
        assert!(
            moved_reason(capture::Moved::Unsupported(io()), dir)
                .unwrap()
                .contains("no risk to replace")
        );
        assert!(
            moved_reason(capture::Moved::Failed(io()), dir)
                .unwrap()
                .contains("cannot move its own folder")
        );
    }

    /// A stopped export removes its own folder, leaves one that another process moved
    /// whole, and names one that it cannot remove.
    #[test]
    fn a_stopped_export_discards_only_its_own_folder() {
        let base = tempfile::tempdir().unwrap();
        let parent = std::fs::canonicalize(base.path()).unwrap();
        let gone = capture::Staging::make(&parent, b".gossil-export-a").unwrap();
        std::fs::write(gone.path().join("f"), "x").unwrap();
        assert_eq!(discard(&gone), "");
        assert!(!parent.join(".gossil-export-a").exists());
        let moved = capture::Staging::make(&parent, b".gossil-export-b").unwrap();
        std::fs::rename(parent.join(".gossil-export-b"), parent.join("away")).unwrap();
        assert!(discard(&moved).contains("another process moved its own folder"));
        assert!(parent.join("away").exists());
        // Root removes from any folder, so only another user sees the failure.
        // SAFETY: geteuid has no preconditions.
        let root = unsafe { libc::geteuid() } == 0;
        root.then_some(())
            .map_or_else(|| a_stuck_folder_is_named(&parent), drop);
    }

    /// A folder that the export cannot empty is named, with the step to remove it.
    fn a_stuck_folder_is_named(parent: &Path) {
        use std::os::unix::fs::PermissionsExt;
        let stuck = capture::Staging::make(parent, b".gossil-export-c").unwrap();
        let sub = stuck.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(sub.join("f"), "x").unwrap();
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o500)).unwrap();
        assert!(discard(&stuck).contains("cannot be removed"));
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o700)).unwrap();
    }

    /// The files of a capture are those below its folder, with their paths below it.
    #[test]
    fn a_capture_is_the_files_below_its_folder() {
        let files = [
            file(".gossil/capture/a/x"),
            file(".gossil/capture/a/d/y"),
            file(".gossil/capture/ab/z"),
            file("notes/a"),
        ];
        let rels: Vec<&str> = capture_files(&files, "a")
            .iter()
            .map(|(rel, _)| *rel)
            .collect();
        assert_eq!(rels, ["x", "d/y"]);
        assert_eq!(
            capture_names(&files).into_iter().collect::<Vec<_>>(),
            ["a", "ab"]
        );
    }

    /// Two paths that fold to one name, or a file that folds to a folder of another, are
    /// found, with both spellings.
    #[test]
    fn paths_that_fold_to_one_name_are_found() {
        let pair = |one: &str, two: &str| Some((one.to_owned(), two.to_owned()));
        assert_eq!(folded_pair(&["A.txt", "a.txt"]), pair("A.txt", "a.txt"));
        assert_eq!(folded_pair(&["Doc/x", "doc"]), pair("Doc", "doc"));
        assert_eq!(folded_pair(&["Ä", "x", "ä"]), pair("Ä", "ä"));
        assert_eq!(folded_pair(&["a/B/c", "a/b/d"]), pair("a/B", "a/b"));
        assert_eq!(folded_pair(&["ασ", "ας"]), pair("ασ", "ας"));
        assert_eq!(folded_pair(&["a", "b", "a.txt", "d/a", "d/b"]), None);
        assert_eq!(folded_pair(&["a", "a/b"]), pair("a", "a"));
    }

    /// A control character is escaped, and other text stays as it is.
    #[test]
    fn control_characters_are_escaped() {
        assert_eq!(shown("plain é"), "plain é");
        assert_eq!(shown("a\nb\u{1b}"), "a\\nb\\u{1b}");
    }

    /// Each temporary name is new and starts with the prefix of an export.
    #[test]
    fn temporary_names_are_new() {
        let one = temp_name("a");
        assert!(one.to_str().unwrap().starts_with(".gossil-export-"));
        assert_ne!(one, temp_name("b"));
    }
}
