//! Show the changes of tracked files, for `gos v diff`, as `fossil diff` does.
//!
//! The diff compares two versions, or a version and the working files of the
//! checkout. A name selects each version as it selects the target of `update`.
//! With no names, it compares the version that the checkout is at with the working
//! files. The output follows `diff_version_to_checkout` and `diff_two_versions` of
//! Fossil's `src/diffcmd.c`. It prints the `ADDED`, `DELETED`, `MISSING` and `CHANGED`
//! lines, the `Index:` line, the `---` and `+++` lines and the hunks of
//! [`crate::diff::unified`]. The diff writes nothing.
//!
//! A file of a version whose bytes `gos v purge` removed gets the line `PATH: purged on
//! DATE` in the place of its other lines, unless a pending add of the path prints `ADDED`.
//!
//! ## Recommendations
//! Give the output to a buffered writer, as it comes. The diff holds in memory only the
//! two versions of one file at a time.
use super::compartment_read::{
    ReadParts, ReadVersion, ReadWork, part_at, point_parts, read_parts, read_version,
};
use super::recorded_history::RecordedFile;
use super::tracking::{TrackingLimits, capture};
use super::update::Line;
use super::{AdmissionLimits, LocalOwnerRepository, StorageError, TrackedState};
use crate::diff::DiffLimits;
use crate::diff::unified::{self, Text};

/// One request to show the changes of files.
pub struct DiffRequest<'a> {
    /// The version name of `--from`, or `None` for the version of the checkout.
    pub from: Option<&'a str>,
    /// The version name of `--to`, or `None` for the working files.
    pub to: Option<&'a str>,
    /// The files and directories to show, relative to the root. `.` or none shows all.
    pub paths: &'a [String],
    /// Print one line for each changed file in place of its changes, as `--brief`.
    pub brief: bool,
    /// Show the whole text of an added, removed or missing file, as `-v`.
    pub verbose: bool,
    /// The lines of context, from [`crate::diff::unified::context_lines`].
    pub context: i32,
    /// The value of `--compartment`: `main` for the code, the name of one compartment,
    /// or `None` for the code and every compartment.
    pub compartment: Option<&'a str>,
}

/// The limits of the line diff of one pair of files.
///
/// Fossil sets none. The line diff caps the two files at 2 GiB and 1,000,000 lines
/// together. Past them, the diff prints [`unified::TOO_LARGE`] for the file.
const LIMITS: DiffLimits = DiffLimits {
    max_input_bytes: i32::MAX as usize,
    max_lines: 1_000_000,
    max_edits: 1_000_001,
    max_work: 1 << 36,
};

/// The output of a diff.
type Out<'a> = &'a mut dyn FnMut(&[u8]) -> std::io::Result<()>;

/// The files and directories that the command names, and whether each matched.
struct Filter<'a> {
    /// Each name as given, its simplified path and whether a file matched it, or `None`
    /// to show every file.
    names: Option<Vec<(&'a str, String, bool)>>,
}

impl<'a> Filter<'a> {
    /// Build the filter of the names, as Fossil's `diff_cmd` does. Each name is
    /// simplified as Fossil's `file_tree_name` simplifies it, so `./a` is `a` and `d/` is
    /// `d`. A name that is `.` once simplified shows all.
    /// # Arguments
    /// * `paths` - The names, relative to the root.
    /// * `tracking` - The path ceilings.
    /// # Returns
    /// The filter.
    /// # Errors
    /// Refuses a name that is not a path under the root once simplified.
    fn new(paths: &'a [String], tracking: TrackingLimits) -> Result<Self, StorageError> {
        let bounds = crate::file_path::Limits {
            max_input_bytes: tracking.path_bytes,
            max_output_bytes: tracking.path_bytes,
        };
        let mut names = Vec::with_capacity(paths.len());
        for path in paths {
            let simple = crate::file_path::simplify_name(path.as_bytes(), false, bounds)
                .ok()
                .and_then(|bytes| String::from_utf8(bytes).ok())
                .ok_or(StorageError::state("invalid tracking path"))?;
            if simple == "." {
                return Ok(Self { names: None });
            }
            // A captured path, below `.gossil/capture/`, is a name too, and so is the
            // folder that holds them all.
            if simple != super::compartment_branch::CAPTURED.trim_end_matches('/') {
                capture::checked_name(&simple, tracking)?;
            }
            names.push((path.as_str(), simple, false));
        }
        Ok(Self {
            names: (!names.is_empty()).then_some(names),
        })
    }

    /// Say whether a file is a named file or below a named directory, and mark the
    /// first name that matches, as Fossil's `file_dir_match` does.
    /// # Arguments
    /// * `file` - The path of the file.
    /// # Returns
    /// Whether to show the file.
    fn matches(&mut self, file: &str) -> bool {
        let Some(names) = &mut self.names else {
            return true;
        };
        let found = names.iter_mut().find(|(_, name, _)| {
            file == name
                || (file.len() > name.len()
                    && file.starts_with(name.as_str())
                    && file.as_bytes()[name.len()] == b'/')
        });
        found.map(|(_, _, used)| *used = true).is_some()
    }
}

/// Write to the output, and keep a failure as the cause of the refusal.
/// # Arguments
/// * `out` - The output.
/// * `bytes` - The bytes.
/// # Returns
/// Success after the write.
/// # Errors
/// Refuses a failed write.
fn put(out: Out<'_>, bytes: &[u8]) -> Result<(), StorageError> {
    out(bytes).map_err(|error| StorageError::caused(format!("diff output: {error}"), error))
}

/// The options of the output, and the output.
struct Printer<'o> {
    /// The output.
    out: Out<'o>,
    /// Whether `--brief` asks for one `CHANGED` line for each changed file.
    brief: bool,
    /// The lines of context.
    context: i32,
    /// The line of the part, which the next write prints first.
    header: Option<String>,
}

impl Printer<'_> {
    /// Write bytes, after the line of the part when it is still to print.
    /// # Arguments
    /// * `bytes` - The bytes.
    /// # Returns
    /// Success after the write.
    /// # Errors
    /// Refuses a failed write.
    fn put(&mut self, bytes: &[u8]) -> Result<(), StorageError> {
        if let Some(header) = self.header.take() {
            put(self.out, header.as_bytes())?;
        }
        put(self.out, bytes)
    }

    /// Write the `Index:` line and its rule of 66 `=`, as `diff_print_index` does,
    /// except under `--brief`.
    /// # Arguments
    /// * `path` - The path.
    /// # Returns
    /// Success after the write.
    /// # Errors
    /// Refuses a failed write.
    fn index(&mut self, path: &str) -> Result<(), StorageError> {
        if self.brief {
            return Ok(());
        }
        self.put(format!("Index: {path}\n{}\n", "=".repeat(66)).as_bytes())
    }

    /// Write the `---` and `+++` lines, as `diff_print_filenames` does.
    /// # Arguments
    /// * `left` - The old name.
    /// * `right` - The new name.
    /// * `side` - Whether the file is added or deleted, which names `/dev/null`.
    /// # Returns
    /// Success after the write.
    /// # Errors
    /// Refuses a failed write.
    fn names(&mut self, left: &str, right: &str, side: Side) -> Result<(), StorageError> {
        let left = if side == Side::Added {
            "/dev/null"
        } else {
            left
        };
        let right = if side == Side::Deleted {
            "/dev/null"
        } else {
            right
        };
        self.put(format!("--- {left}\t\n+++ {right}\t\n").as_bytes())
    }

    /// Write the hunks, or the binary or size text in their place.
    /// # Arguments
    /// * `text` - The comparison.
    /// # Returns
    /// Success after the write.
    /// # Errors
    /// Refuses a failed write.
    fn body(&mut self, text: &Text<'_>) -> Result<(), StorageError> {
        match text {
            Text::Binary => self.put(unified::BINARY.as_bytes()),
            Text::TooLarge => self.put(unified::TOO_LARGE.as_bytes()),
            Text::Script(script) => script
                .write(self.context, self.out)
                .map_err(|error| StorageError::caused(format!("diff output: {error}"), error)),
        }
    }

    /// Show the changes from bytes of a version to a working file, as `diff_file`
    /// does: one `CHANGED` line under `--brief`, else the names and the hunks, when
    /// there is a hunk.
    /// # Arguments
    /// * `old` - The bytes of the version.
    /// * `new` - The bytes of the working file, empty when there is none.
    /// * `path` - The path.
    /// * `right` - The new name: the path, or `/dev/null` when there is no file.
    /// * `side` - Whether the file is added or deleted.
    /// # Returns
    /// Success after the write.
    /// # Errors
    /// Refuses a failed write.
    fn file(
        &mut self,
        old: &[u8],
        new: &[u8],
        path: &str,
        right: &str,
        side: Side,
    ) -> Result<(), StorageError> {
        if self.brief {
            if old != new {
                self.put(format!("CHANGED  {path}\n").as_bytes())?;
            }
            return Ok(());
        }
        let (a, b) = (unified::without_bom(old), unified::without_bom(new));
        let text = unified::text_diff(&a, &b, LIMITS);
        if matches!(&text, Text::Script(script) if script.is_empty()) {
            return Ok(());
        }
        self.names(path, right, side)?;
        self.body(&text)?;
        self.put(b"\n")
    }

    /// Show the changes between bytes of two versions, as `diff_file_mem` does: the
    /// names, the hunks and an empty line, even with no hunk.
    /// # Arguments
    /// * `old` - The old bytes, empty for an added file.
    /// * `new` - The new bytes, empty for a deleted file.
    /// * `path` - The path.
    /// * `side` - Whether the file is added or deleted.
    /// # Returns
    /// Success after the write.
    /// # Errors
    /// Refuses a failed write.
    fn versions(
        &mut self,
        old: &[u8],
        new: &[u8],
        path: &str,
        side: Side,
    ) -> Result<(), StorageError> {
        let (a, b) = (unified::without_bom(old), unified::without_bom(new));
        let text = unified::text_diff(&a, &b, LIMITS);
        self.names(path, path, side)?;
        self.body(&text)?;
        self.put(b"\n")
    }
}

/// Whether a file of the diff is added, deleted or neither, as Fossil's
/// `DIFF_FILE_ADDED` and `DIFF_FILE_DELETED`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    /// Neither.
    Both,
    /// Added: the old name is `/dev/null`.
    Added,
    /// Deleted: the new name is `/dev/null`.
    Deleted,
}

/// One row of the comparison of a version with the working files, as a row of the
/// query of Fossil's `diff_version_to_checkout`.
struct WorkRow<'a> {
    /// The path.
    path: &'a str,
    /// The file is removed: a pending removal, or a file of the old version only.
    deleted: bool,
    /// The checkout record says that the file changed.
    changed: bool,
    /// The file is new: a pending addition, or a file of the checkout only.
    new: bool,
    /// The hash of the old bytes, or `None` for none.
    old: Option<&'a str>,
}

/// List the rows of the comparison of a version with the working files.
///
/// With no `--from`, the rows are the tracked files that are not unchanged. With
/// `--from`, they join the files of that version with the tracked files, as the three
/// parts of Fossil's query do.
/// # Arguments
/// * `changes` - The state of each tracked file, in path order.
/// * `current` - The files of the version that the checkout is at.
/// * `from` - The files of the `--from` version, or `None`.
/// # Returns
/// The rows, in path order.
fn work_rows<'a>(
    changes: &'a [super::TrackedChange],
    current: &'a [RecordedFile],
    from: Option<&'a [RecordedFile]>,
) -> Vec<WorkRow<'a>> {
    // Maps keep the join linear in the count of files, as the indexes of Fossil's query do.
    let map = |files: &'a [RecordedFile]| {
        files
            .iter()
            .map(|file| (file.path.as_str(), file.hash.as_str()))
            .collect::<std::collections::HashMap<&str, &str>>()
    };
    let current = map(current);
    let recorded = |path: &str| current.get(path).copied();
    let Some(from) = from else {
        return changes
            .iter()
            .filter(|change| change.state != TrackedState::Unchanged)
            .map(|change| WorkRow {
                path: &change.path,
                deleted: change.state == TrackedState::Removed,
                changed: true,
                new: change.state == TrackedState::Added,
                old: (change.state != TrackedState::Added)
                    .then(|| recorded(&change.path))
                    .flatten(),
            })
            .collect();
    };
    let old = map(from);
    let tracked: std::collections::HashSet<&str> =
        changes.iter().map(|change| change.path.as_str()).collect();
    let mut rows = Vec::new();
    for change in changes {
        let mine = recorded(&change.path).filter(|_| change.state != TrackedState::Added);
        match old.get(change.path.as_str()) {
            Some(hash) => {
                if change.state != TrackedState::Unchanged || mine != Some(*hash) {
                    rows.push(WorkRow {
                        path: &change.path,
                        deleted: change.state == TrackedState::Removed,
                        changed: change.state != TrackedState::Unchanged,
                        new: change.state == TrackedState::Added,
                        old: Some(hash),
                    });
                }
            }
            None => rows.push(WorkRow {
                path: &change.path,
                deleted: false,
                changed: false,
                new: true,
                old: None,
            }),
        }
    }
    for file in from {
        if !tracked.contains(file.path.as_str()) {
            rows.push(WorkRow {
                path: &file.path,
                deleted: true,
                changed: false,
                new: false,
                old: None,
            });
        }
    }
    rows.sort_by(|a, b| a.path.cmp(b.path));
    rows
}

/// Read the bytes of a file of a version through the chain reader. The caller first names
/// each file that `gos v purge` removed, through [`purged_lines`], and does not read it.
/// # Arguments
/// * `tx` - The read transaction.
/// * `principal` - The owner.
/// * `file` - The file, or `None` for no file.
/// * `work` - The operation ledger.
/// # Returns
/// The bytes, empty for no file.
/// # Errors
/// Refuses a file over the ceiling of one artifact and corrupt content.
async fn read_file(
    tx: &mut crate::storage::WriteTransaction<'_>,
    principal: &crate::storage::policy::Principal,
    file: Option<&RecordedFile>,
    work: &mut crate::storage::content::Budget,
) -> Result<Vec<u8>, StorageError> {
    match file {
        Some(file) => {
            tx.read_recording_content_budget(principal, &file.hash, work)
                .await
        }
        None => Ok(Vec::new()),
    }
}

/// Give the lines that name the purge of the files of one path of a diff, by the rule of a
/// purged working file (`purge_time` of `purge.rs`). The diff prints them in the place of
/// every other line of the path, and reads no byte of it.
/// # Arguments
/// * `tx` - The read transaction.
/// * `path` - The path, as the diff prints it.
/// * `files` - The files of the versions that the diff compares at the path, old first.
/// # Returns
/// `PATH: purged on DATE` and a line end for each file that `gos v purge` removed, less a
/// line equal to the one before it. The text is empty when the SQLite file holds each file.
/// # Errors
/// Refuses SQL failures.
async fn purged_lines(
    tx: &mut crate::storage::WriteTransaction<'_>,
    path: &str,
    files: [Option<&RecordedFile>; 2],
) -> Result<String, StorageError> {
    let mut lines = String::new();
    for file in files.into_iter().flatten() {
        if let Some(at) = tx.purge_time(file).await? {
            let line = format!("{}\n", super::purge::purged_line(path, &at));
            if !lines.ends_with(&line) {
                lines.push_str(&line);
            }
        }
    }
    Ok(lines)
}

/// What one part of a diff compares: the code, or one compartment.
struct Part {
    /// The line that names the commits of the part, printed before its first output.
    /// The code has none, unless a version of a compartment chose its commit.
    header: Option<String>,
    /// The registry ID of the compartment, or `None` for the code.
    owner: Option<String>,
    /// The files of the old side: the version of `--from`, or the version that the
    /// working copy shows of the part, in byte order of path.
    old: Vec<RecordedFile>,
    /// The files of the version of `--to`, when there is one.
    new: Option<Vec<RecordedFile>>,
    /// The files of the version that the working copy shows of the part, for a diff
    /// with the working files.
    current: Vec<RecordedFile>,
}

/// Name a commit of a part in the line of the part.
/// # Arguments
/// * `commit` - The commit, or `None` when the part has none.
/// # Returns
/// `check-in HASH`, or `no check-in`.
fn commit_words(commit: Option<&super::recorded_history::RecordedCommit>) -> String {
    commit.map_or_else(
        || "no check-in".to_owned(),
        |commit| format!("check-in {}", commit.hash),
    )
}

/// Give the files of a commit in byte order of path, or none.
/// # Arguments
/// * `commit` - The commit, or `None`.
/// # Returns
/// The files.
fn sorted_files(commit: Option<super::recorded_history::RecordedCommit>) -> Vec<RecordedFile> {
    let mut files = commit.map_or_else(Vec::new, |commit| commit.files);
    files.sort_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));
    files
}

impl LocalOwnerRepository {
    /// Show the changes of files between two versions, or between a version and the
    /// working files, and give the text to `out` as it comes.
    ///
    /// In one read transaction, the method makes the checks that every command makes, reads
    /// the branches of the history and selects each version, as `update` does. With `--to`, it compares
    /// the two versions file by file in path order, as `fossil diff --from A --to B`
    /// does. Without it, it compares the version of `--from`, or the version that the
    /// checkout is at, with the working files, as `fossil diff` does. It finds the
    /// changed files as `status` does, and reads each working file that it shows
    /// through the checkout root. It reads each version of a file through the chain
    /// reader.
    ///
    /// It shows the code first, then each compartment that the working copy shows, in
    /// the order of its registry ID, or only the part that `compartment` names (D1 of the
    /// compartment addressing amendment). Each compartment starts with a line
    /// `COMPARTMENT NAME: from OLD to NEW` before its first change. A version names a
    /// check-in of one part, and each other part takes its commit at the date of that
    /// version. So the code has that line too when a version names a check-in C.
    ///
    /// A file of a version whose bytes `gos v purge` removed, of the code or of a
    /// compartment, gets the line `PATH: purged on DATE` in the place of each other line of
    /// its path, by the rule of `purge_time` of `purge.rs`. The method reads no byte of
    /// it. A pending add of the path prints `ADDED`. In a plain diff, the working copy
    /// tracks no such path.
    ///
    /// When a named path matched no file to show, and nothing is at that path under
    /// the root, the method refuses the path. Like Fossil, it gives the refusal
    /// `not found: 'PATH'` after the output. It does not refuse a named file that
    /// exists and did not change.
    /// # Arguments
    /// * `checkout` - The admitted checkout.
    /// * `request` - The versions, the paths and the options of the output.
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `tracking` - The path ceilings.
    /// * `out` - Takes the text.
    /// # Returns
    /// A note when the read shows the code only, because the proof refuses the state of
    /// the compartments, after `out` took the text.
    /// # Errors
    /// Refuses `--to` without `--from`, an invalid path, an unknown or ambiguous
    /// version name, an unknown compartment, a named path that matched nothing, a file
    /// over the ceiling of one artifact and corrupt content. It also refuses a working
    /// file that changes while the method reads it, the checks of each command and
    /// filesystem failures. A failure of `out` stops the diff with that failure as its
    /// cause.
    /// # Examples
    /// ```no_run
    /// async fn changes(owner: &mut gossil::storage::LocalOwnerRepository,
    ///     limits: gossil::storage::AdmissionLimits, tracking: gossil::storage::TrackingLimits) {
    ///     let mut text = Vec::new();
    ///     let request = gossil::storage::DiffRequest {
    ///         from: None, to: None, paths: &[], brief: false, verbose: false, context: 5,
    ///         compartment: None,
    ///     };
    ///     owner.diff_files("work", request, limits, tracking, &mut |chunk| {
    ///         text.extend_from_slice(chunk);
    ///         Ok(())
    ///     }).await.unwrap();
    /// }
    /// ```
    #[allow(
        clippy::too_many_lines,
        reason = "one read transaction selects the parts and shows each as fossil diff does"
    )]
    pub async fn diff_files(
        &mut self,
        checkout: &str,
        request: DiffRequest<'_>,
        limits: AdmissionLimits,
        tracking: TrackingLimits,
        out: Out<'_>,
    ) -> Result<Option<String>, StorageError> {
        if request.to.is_some() && request.from.is_none() {
            return Err(StorageError::state("must use --from if --to is present"));
        }
        let mut filter = Filter::new(request.paths, tracking)?;
        let (content, mut work, mut parse) = super::verification::proof_ledgers(limits)?;
        let largest = tracking
            .retained_bytes
            .min(u64::from(content.max_output_bytes));
        let limits = AdmissionLimits {
            content,
            parser: limits.parser,
        };
        let mut printer = Printer {
            out,
            brief: request.brief,
            context: request.context,
            header: None,
        };
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut work)
                .await?;
            tx.require_native_checkout().await?;
            tx.check_recording_state(&self.principal, limits, &mut work)
                .await?;
            let view = tx
                .read_checkout_view_budgeted(&self.principal, checkout, &mut work)
                .await?;
            let scope = tx
                .read_scope("diff", request.compartment, &mut work)
                .await?;
            let ReadParts { shown, scope, note } = read_parts(
                &mut tx,
                &self.principal,
                checkout,
                scope,
                limits,
                (&mut work, &mut parse),
            )
            .await?;
            let line = Line::read(
                &mut tx,
                &self.principal,
                checkout,
                limits,
                &mut work,
                &mut parse,
            )
            .await?;
            let principal = &self.principal;
            // The commits of each part that the command covers: the code first, then
            // each compartment in the order of its registry ID.
            let mut parts = Vec::new();
            {
                let mut read = ReadWork {
                    principal,
                    limits,
                    work: &mut work,
                    parse: &mut parse,
                };
                let mut version = async |name: Option<&str>| match name {
                    Some(name) => read_version(&mut tx, &line, name, &mut read)
                        .await
                        .map(Some),
                    None => Ok(None),
                };
                let from = version(request.from).await?;
                let to = version(request.to).await?;
                let dated = |version: &Option<ReadVersion>| {
                    version
                        .as_ref()
                        .is_some_and(|version| version.owner.is_some())
                };
                let code_header = dated(&from) || dated(&to);
                let mut read = ReadWork {
                    principal,
                    limits,
                    work: &mut work,
                    parse: &mut parse,
                };
                // A point covers only the compartments that it names.
                let named = point_parts(
                    "diff",
                    &scope,
                    note.as_deref(),
                    &[from.as_ref(), to.as_ref()],
                )?;
                let all = std::iter::once(None).chain(shown.iter().map(Some));
                for part in all.filter(|part| {
                    scope.covers(part.map(|c| c.id.as_str()))
                        && named.as_ref().is_none_or(|parts| parts.names(*part))
                }) {
                    let current = part_at(
                        &mut tx,
                        &line,
                        part,
                        None,
                        &mut read,
                        super::compartment_read::AtHead::Shown,
                    )
                    .await?;
                    let old = match &from {
                        Some(from) => {
                            part_at(
                                &mut tx,
                                &line,
                                part,
                                Some(from),
                                &mut read,
                                super::compartment_read::AtHead::Shown,
                            )
                            .await?
                        }
                        None => current.clone(),
                    };
                    let new = match &to {
                        Some(to) => Some(
                            part_at(
                                &mut tx,
                                &line,
                                part,
                                Some(to),
                                &mut read,
                                super::compartment_read::AtHead::Shown,
                            )
                            .await?,
                        ),
                        None => None,
                    };
                    let name = part.map_or("main", |c| c.name.as_str());
                    let header = (part.is_some() || code_header).then(|| {
                        format!(
                            "COMPARTMENT {name}: from {} to {}\n",
                            commit_words(old.as_ref()),
                            new.as_ref().map_or_else(
                                || "the working files".to_owned(),
                                |new| commit_words(new.as_ref())
                            )
                        )
                    });
                    // A captured path is no working file, so a diff with the working
                    // files leaves it out. A diff of two versions shows it.
                    let working = |files: Vec<RecordedFile>| {
                        if request.to.is_some() {
                            files
                        } else {
                            files
                                .into_iter()
                                .filter(|file| !super::compartment_branch::captured(&file.path))
                                .collect()
                        }
                    };
                    parts.push(Part {
                        header,
                        owner: part.map(|c| c.id.clone()),
                        old: working(sorted_files(old)),
                        new: new.map(sorted_files),
                        current: working(sorted_files(current)),
                    });
                }
            }
            if request.to.is_some() {
                for part in &parts {
                    printer.header = part.header.clone();
                    let (from, to) = (&part.old, part.new.as_deref().unwrap_or_default());
                    let (mut i, mut j) = (0, 0);
                    while i < from.len() || j < to.len() {
                        let order = match (from.get(i), to.get(j)) {
                            (Some(a), Some(b)) => a.path.as_bytes().cmp(b.path.as_bytes()),
                            (Some(_), None) => std::cmp::Ordering::Less,
                            _ => std::cmp::Ordering::Greater,
                        };
                        let (old, new, side) = match order {
                            std::cmp::Ordering::Less => {
                                i += 1;
                                (Some(&from[i - 1]), None, Side::Deleted)
                            }
                            std::cmp::Ordering::Greater => {
                                j += 1;
                                (None, Some(&to[j - 1]), Side::Added)
                            }
                            std::cmp::Ordering::Equal => {
                                i += 1;
                                j += 1;
                                (Some(&from[i - 1]), Some(&to[j - 1]), Side::Both)
                            }
                        };
                        let path = old.or(new).map_or("", |file| file.path.as_str());
                        if !filter.matches(path)
                            || (side == Side::Both && old.map(|f| &f.hash) == new.map(|f| &f.hash))
                        {
                            continue;
                        }
                        // A purged working file of either version names the purge in
                        // the place of its other lines.
                        let purged = purged_lines(&mut tx, path, [old, new]).await?;
                        if !purged.is_empty() {
                            printer.put(purged.as_bytes())?;
                            continue;
                        }
                        match side {
                            Side::Deleted => printer.put(format!("DELETED {path}\n").as_bytes())?,
                            Side::Added => printer.put(format!("ADDED   {path}\n").as_bytes())?,
                            Side::Both if request.brief => {
                                printer.put(format!("CHANGED {path}\n").as_bytes())?;
                                continue;
                            }
                            Side::Both => {}
                        }
                        if request.brief || (side != Side::Both && !request.verbose) {
                            continue;
                        }
                        printer.index(path)?;
                        let old = read_file(&mut tx, principal, old, &mut work).await?;
                        let new = read_file(&mut tx, principal, new, &mut work).await?;
                        printer.versions(&old, &new, path, side)?;
                    }
                }
            }
            let classified = if request.to.is_none() {
                tx.classify_scoped(
                    checkout,
                    &view.registered_root,
                    (false, largest),
                    tracking,
                    &mut work,
                    &|owner| scope.covers(owner),
                )
                .await?
            } else {
                super::edits::Classified {
                    changes: Vec::new(),
                    owners: Vec::new(),
                    unreadable: None,
                    denied: None,
                }
            };
            let root = tx
                .open_tracking_root(checkout, &view.registered_root, &mut work)
                .await?;
            let protected = tx.tracking_protected_paths()?;
            let protected: Vec<&std::path::Path> = protected.iter().map(|p| p.as_path()).collect();
            let guard = tx.tracking_guard(&root)?;
            let pass = capture::Pass::guarded(&root, &protected, &guard)?;
            // Fossil's `vfile_check_signature` refuses each tracked file with a version
            // that is no longer an ordinary file, before any output and whatever the
            // named paths.
            let mut odd = String::new();
            for change in classified
                .changes
                .iter()
                .filter(|c| c.state == TrackedState::Edited)
            {
                if !pass.ordinary(&change.path)? {
                    let full = pass.full_name(&change.path);
                    odd.push_str(&format!("not an ordinary file: {full}\n"));
                }
            }
            if !odd.is_empty() {
                return Err(StorageError::state(format!(
                    "{odd}abort due to prior errors"
                )));
            }
            for part in parts.iter().filter(|_| request.to.is_none()) {
                printer.header = part.header.clone();
                // The tracked paths of the part, in path order.
                let changes: Vec<super::TrackedChange> = classified
                    .changes
                    .iter()
                    .zip(&classified.owners)
                    .filter(|(_, owner)| *owner == &part.owner)
                    .map(|(change, _)| change.clone())
                    .collect();
                // Without a version, each working file is compared with the version that
                // its part shows: the head of the code, or the C of its compartment.
                let from = request.from.is_some().then_some(part.old.as_slice());
                // The files of the version that the rows compare with, by path.
                let version: std::collections::HashMap<&str, &RecordedFile> = from
                    .unwrap_or(&part.current)
                    .iter()
                    .map(|file| (file.path.as_str(), file))
                    .collect();
                for row in work_rows(&changes, &part.current, from) {
                    if !filter.matches(row.path) {
                        continue;
                    }
                    // A purged working file of the version names the purge in the place
                    // of its other lines, unless the row is a pending add.
                    if !row.new {
                        let held = version.get(row.path).copied();
                        let purged = purged_lines(&mut tx, row.path, [held, None]).await?;
                        if !purged.is_empty() {
                            printer.put(purged.as_bytes())?;
                            continue;
                        }
                    }
                    let exists = pass.present(row.path, tracking)?;
                    let mut side = Side::Both;
                    let mut old = row.old;
                    if row.deleted {
                        printer.put(format!("DELETED  {}\n", row.path).as_bytes())?;
                        side = Side::Deleted;
                    } else if !exists {
                        printer.put(format!("MISSING  {}\n", row.path).as_bytes())?;
                    } else if row.new {
                        printer.put(format!("ADDED    {}\n", row.path).as_bytes())?;
                        side = Side::Added;
                        old = None;
                    }
                    let quiet = row.deleted || !exists || row.new;
                    if quiet && !request.verbose {
                        continue;
                    }
                    // Fossil reads no working file for a pending removal.
                    if exists && side != Side::Deleted && !pass.regular_leaf(row.path)? {
                        // Fossil follows a symlink, and under --brief it names the file.
                        if request.brief {
                            printer.put(format!("CHANGED  {}\n", row.path).as_bytes())?;
                            continue;
                        }
                        printer.index(row.path)?;
                        printer.names(row.path, row.path, side)?;
                        printer.put(unified::SYMLINK.as_bytes())?;
                        continue;
                    }
                    let old = match old {
                        Some(hash) => {
                            tx.read_recording_content_budget(principal, hash, &mut work)
                                .await?
                        }
                        None => Vec::new(),
                    };
                    let disk = if exists && side != Side::Deleted {
                        let read =
                            pass.observe_and_read(row.path, tracking, largest, &mut work, |_| true);
                        match read? {
                            (_, capture::Read::Bytes(bytes)) => Some(bytes),
                            // Fossil's `file_same_as_blob` reads a changed file only when its
                            // size is that of the old version, and stops at the read before
                            // the Index: line. A file of another size, or one that the
                            // checkout does not count as changed, differs without a read, so
                            // Fossil prints its Index: line and then stops at the read.
                            (stat, capture::Read::Skipped | capture::Read::Denied) => {
                                if !row.changed || usize::try_from(stat.size) != Ok(old.len()) {
                                    printer.index(row.path)?;
                                }
                                return Err(capture::cannot_open(&pass.full_name(row.path)));
                            }
                        }
                    } else {
                        None
                    };
                    if row.changed && side != Side::Deleted && disk.as_deref() == Some(&old[..]) {
                        continue;
                    }
                    let right = if disk.is_some() {
                        row.path
                    } else {
                        "/dev/null"
                    };
                    printer.index(row.path)?;
                    printer.file(
                        &old,
                        disk.as_deref().unwrap_or_default(),
                        row.path,
                        right,
                        side,
                    )?;
                }
            }
            if let Some(names) = &filter.names {
                for (name, path, used) in names {
                    // Fossil's `file_isdir` follows a symlink, and is 0 only when nothing
                    // is at the end of it.
                    // A captured path is no working file: a diff with the working
                    // files leaves it out, and only a diff of two versions can miss it.
                    let captured = path
                        == super::compartment_branch::CAPTURED.trim_end_matches('/')
                        || super::compartment_branch::captured(path);
                    let missing = if captured {
                        request.to.is_some()
                    } else {
                        !pass.found(path, tracking)?
                    };
                    if !used && missing {
                        return Err(StorageError::state(format!("not found: '{name}'")));
                    }
                }
            }
            pass.finish()?;
            Ok(note)
        }
        .await;
        let result = tx.record(result);
        tx.commit().await?;
        result
    }
}

#[cfg(test)]
mod tests {
    //! Check the parts of the diff that need no repository.
    use super::*;

    /// A file matches a name or a directory above it, and `.` matches all. Each name is
    /// simplified as Fossil simplifies it, and keeps its spelling for the refusal.
    #[test]
    fn names_match_files_and_directories() {
        let limits = crate::storage::TrackingLimits {
            paths: 10,
            path_bytes: 64,
            components: 8,
            retained_bytes: 1,
            io_buffer_bytes: 1,
        };
        let names = vec!["d/".to_owned(), "./a.txt".to_owned()];
        let mut filter = Filter::new(&names, limits).unwrap();
        assert!(filter.matches("d/x"));
        assert!(!filter.matches("dx"));
        assert!(!filter.matches("b.txt"));
        assert_eq!(
            filter.names.as_ref().unwrap(),
            &[
                ("d/", "d".to_owned(), true),
                ("./a.txt", "a.txt".to_owned(), false)
            ]
        );
        assert!(filter.matches("a.txt"));
        for all in [&["x", "."][..], &["./"], &[]] {
            let all: Vec<String> = all.iter().map(|p| (*p).to_owned()).collect();
            assert!(Filter::new(&all, limits).unwrap().matches("y"), "{all:?}");
        }
        assert!(
            Filter::new(&[".gossil/capture/t/a".to_owned()], limits)
                .unwrap()
                .matches(".gossil/capture/t/a")
        );
        assert!(
            Filter::new(&[".gossil/capture".to_owned()], limits)
                .unwrap()
                .matches(".gossil/capture/t/a")
        );
        for bad in [
            "../a",
            "a/../../b",
            "/abs",
            "",
            ".gossil/x",
            "e/..",
            ".gossil/capture/..",
            ".gossil/capture/.gossil/x",
        ] {
            let error = Filter::new(&[bad.to_owned()], limits).err().unwrap();
            assert_eq!(error.operation, "invalid tracking path", "{bad}");
        }
        let long = "x".repeat(65);
        assert!(Filter::new(&[long], limits).is_err());
    }

    /// The rows of a version against the working files join both sides, as the three
    /// parts of Fossil's query.
    #[test]
    fn rows_join_a_version_and_the_checkout() {
        let file = |path: &str, hash: &str| RecordedFile {
            path: path.into(),
            hash: hash.into(),
            rid: 1,
            mode: 0,
        };
        let change = |path: &str, state| super::super::TrackedChange {
            path: path.into(),
            state,
        };
        let current = [
            file("a", "1"),
            file("b", "2"),
            file("c", "3"),
            file("r", "5"),
        ];
        let changes = [
            change("a", TrackedState::Unchanged),
            change("b", TrackedState::Edited),
            change("c", TrackedState::Unchanged),
            change("n", TrackedState::Added),
            change("r", TrackedState::Removed),
        ];
        let rows = |from| {
            work_rows(&changes, &current, from)
                .iter()
                .map(|r| {
                    (
                        r.path.to_owned(),
                        r.deleted,
                        r.changed,
                        r.new,
                        r.old.map(str::to_owned),
                    )
                })
                .collect::<Vec<_>>()
        };
        let s = |v: &str| Some(v.to_owned());
        assert_eq!(
            rows(None),
            [
                ("b".into(), false, true, false, s("2")),
                ("n".into(), false, true, true, None),
                ("r".into(), true, true, false, s("5")),
            ]
        );
        let old = [
            file("a", "1"),
            file("c", "9"),
            file("gone", "7"),
            file("n", "8"),
        ];
        assert_eq!(
            rows(Some(&old)),
            [
                ("b".into(), false, false, true, None),
                ("c".into(), false, false, false, s("9")),
                ("gone".into(), true, false, false, None),
                ("n".into(), false, true, true, s("8")),
                ("r".into(), false, false, true, None),
            ]
        );
    }
}
