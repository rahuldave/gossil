//! Read the code and each compartment of a working copy, for the commands that only read
//! (D1 of the compartment addressing amendment).
//!
//! `status`, `diff`, `cat`, `timeline` and `log` cover the code and every compartment
//! that the working copy shows. `--compartment NAME` limits a command to one of them.
//! `main` names the code, and the name of a native compartment names that compartment.
//!
//! A version names a check-in of one part, which is a check-in of a code branch or a
//! check-in C of a branch of one compartment. In Gossil alone the code card ties the parts
//! (CBR-02 and CBR-03 of the compartment branches amendment). A C gives the check-in of the
//! code that its card names, and a check-in X of the code gives the paired C of X in each
//! compartment.
//!
//! Over a Git worktree, each other part takes its commit at the date of that version
//! (point j of the compartment addressing amendment). That commit is the newest check-in
//! of its chain of commits whose date is not later than the version, or the check-in that
//! the same `gos v commit` wrote. One commit writes its check-ins under one receipt, so the
//! receipt finds a C that the commit of a code version wrote one millisecond after it.
//!
//! ## Recommendations
//! Resolve `--compartment` through `WriteTransaction::read_scope` and each version through
//! `read_version`, so that every read command reads the parts the same way.
use super::change_at::PointVersion;
use super::compartment_branch::{ShownCompartment, branch_name};
use super::recorded_history::{RecordedCommit, bounded_rows};
use super::update::{Line, columns, text_value};
use super::version_name::{self, Name};
use super::{AdmissionLimits, LocalOwnerRepository, ParseWork, StorageError, TrackedChange, Value};
use crate::storage::{WriteTransaction, content::Budget, policy::Principal};
use std::collections::BTreeSet;

/// The part of a working copy that a read command covers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ReadScope {
    /// The code and every native compartment.
    Every,
    /// The code only, for `--compartment main`.
    Code,
    /// One native compartment.
    One {
        /// Its registry ID.
        id: String,
        /// Its name.
        name: String,
    },
}

impl ReadScope {
    /// Say whether the command covers a part.
    /// # Arguments
    /// * `owner` - The registry ID of a compartment, or `None` for the code.
    /// # Returns
    /// True when the command covers it.
    pub(super) fn covers(&self, owner: Option<&str>) -> bool {
        match self {
            Self::Every => true,
            Self::Code => owner.is_none(),
            Self::One { id, .. } => owner == Some(id.as_str()),
        }
    }
}

/// The refusal of a name that names no compartment.
/// # Arguments
/// * `command` - The command, such as `status`.
/// * `name` - The name.
/// # Returns
/// The refusal.
fn unknown(command: &str, name: &str) -> String {
    format!(
        "{command} --compartment: no compartment is named {name:?}. Give main for the code, or the name of a compartment that gos v compartment list prints."
    )
}

impl WriteTransaction<'_> {
    /// Resolve the value of `--compartment` of a read command.
    ///
    /// No value covers the code and every native compartment. `main` covers the code only.
    /// The name of a native compartment covers that compartment only. The name is exact,
    /// in its letter case.
    /// # Arguments
    /// * `command` - The command, for the refusals.
    /// * `name` - The value, or `None`.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The scope.
    /// # Errors
    /// Refuses `issues`, which holds the tasks of `gos i` and no working file. Also
    /// refuses the label of a Git source, whose working files Git holds, and a name that
    /// names nothing.
    pub(super) async fn read_scope(
        &mut self,
        command: &str,
        name: Option<&str>,
        work: &mut Budget,
    ) -> Result<ReadScope, StorageError> {
        const SHAPE: &str = "compartment row shape";
        let name = match name {
            None => return Ok(ReadScope::Every),
            Some("main") => return Ok(ReadScope::Code),
            Some(name) => name,
        };
        let rows = bounded_rows(
            self,
            "SELECT CAST(compartment_id AS BLOB),CAST(coalesce(role,'') AS BLOB),CAST(coalesce(backend,'') AS BLOB),declaration_payload IS NOT NULL FROM g_compartment WHERE name=?1 ORDER BY scope_key",
            vec![Value::Text(name.into())],
            2,
            4096,
            work,
        )
        .await?;
        // No row reads as a row of no backend, which the last arm refuses.
        let none = vec![
            Value::Blob(Vec::new()),
            Value::Blob(Vec::new()),
            Value::Blob(Vec::new()),
            Value::Integer(0),
        ];
        let [id, role, backend, declared] = columns(rows.first().unwrap_or(&none), SHAPE)?;
        let id = text_value(id, SHAPE)?;
        let role = text_value(role, SHAPE)?;
        let backend = text_value(backend, SHAPE)?;
        match (backend.as_str(), declared, role.as_str()) {
            ("native", Value::Integer(1), _) => Ok(ReadScope::One {
                id,
                name: name.to_owned(),
            }),
            (_, _, "issues") => Err(StorageError::state(format!(
                "{command} --compartment: the compartment issues holds the tasks of gos i, and no working file or check-in. gos i task list lists them."
            ))),
            ("git", _, _) => Err(StorageError::state(format!(
                "{command} --compartment: {name:?} is a Git source, whose working files Git holds. Give main for the code, or the name of a native compartment."
            ))),
            _ => Err(StorageError::state(unknown(command, name))),
        }
    }

    /// Name a path of `--path` that only another part holds, when `--compartment` limits a
    /// command to one part.
    /// # Arguments
    /// * `checkout` - The working copy.
    /// * `scope` - The part that the command covers.
    /// * `states` - The tracked paths of that part.
    /// * `named` - The paths of `--path`, or none.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The refusal of the first named path that a tracked path of another part is at or
    /// below, when no tracked path of the part is at or below it, or `None`.
    /// # Errors
    /// Refuses SQL failures.
    pub(super) async fn outside_scope(
        &mut self,
        checkout: &str,
        scope: &ReadScope,
        states: &[TrackedChange],
        named: &[String],
        work: &mut Budget,
    ) -> Result<Option<String>, StorageError> {
        const SHAPE: &str = "tracked part shape";
        let part = match scope {
            ReadScope::Every => return Ok(None),
            ReadScope::Code => "main",
            ReadScope::One { name, .. } => name.as_str(),
        };
        for name in named.iter().filter(|name| *name != ".") {
            let below = format!("{name}/");
            if states
                .iter()
                .any(|change| change.path == *name || change.path.starts_with(&below))
            {
                continue;
            }
            let rows = bounded_rows(
                self,
                "SELECT CAST(coalesce((SELECT c.name FROM g_compartment c WHERE c.compartment_id=v.compartment LIMIT 1),'main') AS BLOB) FROM g_vfile v WHERE v.checkout_id=?1 AND (v.pathname=?2 OR substr(v.pathname,1,length(?3))=?3) ORDER BY v.pathname LIMIT 1",
                vec![
                    Value::Text(checkout.into()),
                    Value::Text(name.clone()),
                    Value::Text(below),
                ],
                1,
                4096,
                work,
            )
            .await?;
            if let Some(row) = rows.first() {
                let [other] = columns(row, SHAPE)?;
                let other = text_value(other, SHAPE)?;
                return Ok(Some(format!(
                    "{name:?} is a working file of {other}, and --compartment {part} covers only the working files of {part}; nothing was changed"
                )));
            }
        }
        Ok(None)
    }

    /// Give the paths that a working copy tracks as code, pending adds and removals
    /// included.
    /// # Arguments
    /// * `checkout` - The working copy.
    /// * `tracking` - The path ceilings.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The paths.
    /// # Errors
    /// Refuses exhausted ceilings and SQL failures.
    pub(super) async fn code_paths(
        &mut self,
        checkout: &str,
        tracking: super::TrackingLimits,
        work: &mut Budget,
    ) -> Result<BTreeSet<String>, StorageError> {
        let rows = bounded_rows(
            self,
            "SELECT pathname FROM g_vfile WHERE checkout_id=?1 AND compartment IS NULL ORDER BY pathname",
            vec![Value::Text(checkout.into())],
            tracking.paths,
            tracking.path_bytes.saturating_add(64),
            work,
        )
        .await?;
        rows.iter()
            .map(|row| super::compartment_branch::text_cell(row))
            .collect()
    }
}

/// The compartments that a read command reads, and the scope that it then covers.
pub(super) struct ReadParts {
    /// What the working copy shows of each native compartment, or nothing when the read
    /// leaves the compartments out.
    pub(super) shown: Vec<ShownCompartment>,
    /// The scope of the read. It is the code only when the read leaves the compartments
    /// out.
    pub(super) scope: ReadScope,
    /// The note that says why the read leaves the compartments out.
    pub(super) note: Option<String>,
}

/// Give the compartments of a working copy for a read command.
///
/// A read of the code only checks no compartment. A read of every part may find a state
/// of the compartments that the proof refuses, such as a C that a stock `fossil publish`
/// made public. It then reads the code only and gives a note, since reads show what the
/// proof refuses. A read of one compartment refuses that state.
/// # Arguments
/// * `tx` - The read transaction.
/// * `principal` - The authenticated owner.
/// * `checkout` - The working copy.
/// * `scope` - The scope that `--compartment` names.
/// * `limits` - The ceilings of one artifact and one row.
/// * `ledgers` - The operation and parser ledgers.
/// # Returns
/// The compartments, the scope and the note.
/// # Errors
/// The refusals of `WriteTransaction::validate_compartment_rows` for a read of one
/// compartment.
pub(super) async fn read_parts(
    tx: &mut WriteTransaction<'_>,
    principal: &Principal,
    checkout: &str,
    scope: ReadScope,
    limits: AdmissionLimits,
    ledgers: (&mut Budget, &mut ParseWork),
) -> Result<ReadParts, StorageError> {
    let (work, parse) = ledgers;
    if scope == ReadScope::Code {
        return Ok(ReadParts {
            shown: Vec::new(),
            scope,
            note: None,
        });
    }
    match tx
        .targeted_rows(principal, checkout, limits, work, parse)
        .await
    {
        Ok(shown) => Ok(ReadParts {
            shown,
            scope,
            note: None,
        }),
        Err(error) if scope == ReadScope::Every => Ok(ReadParts {
            shown: Vec::new(),
            scope: ReadScope::Code,
            note: Some(left_out(&error)),
        }),
        Err(error) => Err(error),
    }
}

/// The note of a read that leaves the compartments out.
/// # Arguments
/// * `error` - The refusal of the state of the compartments.
/// # Returns
/// The note.
fn left_out(error: &StorageError) -> String {
    format!(
        "NOTE: this read shows the code only, because gos v verify refuses the state of the compartments: {error}"
    )
}

/// A version that a read command names, with the part that it belongs to.
pub(super) struct ReadVersion {
    /// The check-in, with its files. For a point, the first member that the SQLite file
    /// holds.
    pub(super) commit: RecordedCommit,
    /// The registry ID of its compartment, or `None` for a check-in of the code.
    pub(super) owner: Option<String>,
    /// The members of the point that `point:PREFIX` names, or `None` for each other name.
    pub(super) point: Option<PointRead>,
}

/// The members of a point that a read command names as its version.
pub(super) struct PointRead {
    /// The members, with the names of the point.
    pub(super) version: PointVersion,
    /// The check-in C of each member, in the order of the members, or the words that say
    /// why it is unavailable.
    pub(super) commits: Vec<Result<RecordedCommit, String>>,
    /// The one check-in of the code that the point names, or the words that say why it is
    /// unavailable, or `None` when the point names no check-in of the code.
    pub(super) code: Option<Result<RecordedCommit, String>>,
}

impl PointRead {
    /// Give the commit of the code at the point.
    /// # Returns
    /// The one check-in of the code that the point names, or `None` when it names none.
    /// # Errors
    /// Refuses a check-in that the SQLite file no longer holds, and a point that names two
    /// or more check-ins of the code.
    fn code_member(&self) -> Result<Option<RecordedCommit>, StorageError> {
        self.version.one_code()?;
        match &self.code {
            Some(commit) => commit.clone().map(Some).map_err(StorageError::state),
            None => Ok(None),
        }
    }

    /// Give the commit of one compartment at the point.
    /// # Arguments
    /// * `id` - The registry ID of the compartment.
    /// # Returns
    /// The C of its member, or `None` when the point names no C of it.
    /// # Errors
    /// Refuses a member that the SQLite file no longer holds, and a compartment of which the
    /// point names two or more check-ins.
    fn member(&self, id: &str) -> Result<Option<RecordedCommit>, StorageError> {
        self.version.one_of(id)?;
        match self
            .version
            .checkins
            .iter()
            .zip(&self.commits)
            .find(|(member, _)| member.compartment == id)
        {
            Some((_, commit)) => commit.clone().map(Some).map_err(StorageError::state),
            None => Ok(None),
        }
    }
}

/// The parts that the points among the versions of a read command name.
#[derive(Debug)]
pub(super) struct PointParts {
    /// Whether a point names a check-in of the code.
    pub(super) code: bool,
    /// The registry ID of each compartment that a point names.
    pub(super) ids: BTreeSet<String>,
}

impl PointParts {
    /// Say whether the points name a part.
    /// # Arguments
    /// * `part` - The compartment, or `None` for the code.
    /// # Returns
    /// True when a point names a check-in of the part.
    pub(super) fn names(&self, part: Option<&ShownCompartment>) -> bool {
        part.map_or(self.code, |compartment| self.ids.contains(&compartment.id))
    }
}

/// Give the parts that the points among the versions of a read command name.
///
/// `--compartment main` refuses when no point names a check-in of the code, which a point
/// of `gos v commit` names and a point of a Git commit does not. `--compartment NAME`
/// refuses a point with no member of NAME. A read of every part covers only the parts of
/// the points (open question j).
/// # Arguments
/// * `command` - The command, for the refusals.
/// * `scope` - The scope of the read.
/// * `note` - The note of a read that leaves the compartments out, if any.
/// * `versions` - The versions of the command.
/// # Returns
/// The parts of the points, or `None` when no version is a point.
/// # Errors
/// Refuses the scopes above, and a point that names a check-in of a compartment when the
/// read leaves the compartments out.
pub(super) fn point_parts(
    command: &str,
    scope: &ReadScope,
    note: Option<&str>,
    versions: &[Option<&ReadVersion>],
) -> Result<Option<PointParts>, StorageError> {
    let points: Vec<&PointVersion> = versions
        .iter()
        .flatten()
        .filter_map(|version| version.point.as_ref())
        .map(|point| &point.version)
        .collect();
    let Some(first) = points.first() else {
        return Ok(None);
    };
    if let Some(note) = note
        && let Some(point) = points.iter().find(|point| !point.checkins.is_empty())
    {
        return Err(StorageError::state(format!(
            "{command} cannot read {}, which names check-ins of compartments: {note}",
            point.address
        )));
    }
    let parts: BTreeSet<String> = points
        .iter()
        .flat_map(|point| point.checkins.iter().map(|m| m.compartment.clone()))
        .collect();
    let code = points.iter().any(|point| !point.code.is_empty());
    let named =
        |point: &&PointVersion| format!("{} names a check-in of: {}", point.address, point.names());
    let words = || points.iter().map(named).collect::<Vec<_>>().join("; ");
    match scope {
        ReadScope::Code if !code => {
            return Err(StorageError::state(format!(
                "{command} --compartment main: a point {}; {}. {}",
                first.no_code(),
                first.code_words(),
                words()
            )));
        }
        // With two versions, one point that names NAME is enough: the other side reads
        // as no check-in.
        ReadScope::One { id, name } if !parts.contains(id) => {
            return Err(StorageError::state(format!(
                "{command} --compartment {name}: no point names a check-in of the compartment {name}. {}",
                words()
            )));
        }
        _ => {}
    }
    Ok(Some(PointParts { code, ids: parts }))
}

/// The ceilings and ledgers of one read.
pub(super) struct ReadWork<'a> {
    /// The authenticated owner.
    pub(super) principal: &'a Principal,
    /// The ceilings of one artifact and one row.
    pub(super) limits: AdmissionLimits,
    /// The operation ledger.
    pub(super) work: &'a mut Budget,
    /// The parser ledger.
    pub(super) parse: &'a mut ParseWork,
}

/// Find each check-in C whose hash starts with a prefix, and the branch of each.
const C_BY_PREFIX: &str = "SELECT CAST(b.uuid AS BLOB),CAST(x.value AS BLOB) FROM blob b JOIN tagxref x ON x.rid=b.rid AND x.tagid=8 AND x.tagtype>0 JOIN event e ON e.objid=b.rid AND e.type='ci' WHERE substr(b.uuid,1,length(?1))=?1 AND x.value GLOB 'gossil-compartment/*' ORDER BY b.rid LIMIT 2";

/// Give the full hash of the one check-in C that a hash prefix names, for the refusal
/// of a command that takes only a version of the code.
/// # Arguments
/// * `tx` - The transaction.
/// * `name` - A hash prefix of hexadecimal digits.
/// * `width` - The ceiling of one value.
/// * `work` - The operation ledger.
/// # Returns
/// The hash, or `None` when the name is no hash prefix of exactly one C.
/// # Errors
/// Refuses SQL failures.
pub(super) async fn c_named(
    tx: &mut WriteTransaction<'_>,
    name: &str,
    width: usize,
    work: &mut Budget,
) -> Result<Option<String>, StorageError> {
    // The caller gives only a hash prefix, which `version_name::parse` found.
    let prefix = name.to_ascii_lowercase();
    let rows = bounded_rows(tx, C_BY_PREFIX, vec![Value::Text(prefix)], 2, width, work).await?;
    let [row] = rows.as_slice() else {
        return Ok(None);
    };
    let [hash, _] = columns(row, "compartment version shape")?;
    text_value(hash, "compartment version shape").map(Some)
}

/// Resolve the name of a version for a read command.
///
/// A hash or a unique hash prefix may name a check-in C of a compartment, and must then
/// match no version of the code. Each other name selects a version of the code, as
/// `update` selects it.
/// # Arguments
/// * `tx` - The read transaction.
/// * `line` - The versions of the code.
/// * `name` - The name.
/// * `read` - The ceilings and ledgers.
/// # Returns
/// The check-in and its part.
/// # Errors
/// Refuses a prefix that matches two check-ins of any part, and the refusals of
/// [`Line::named_tree`].
pub(super) async fn read_version(
    tx: &mut WriteTransaction<'_>,
    line: &Line,
    name: &str,
    read: &mut ReadWork<'_>,
) -> Result<ReadVersion, StorageError> {
    const SHAPE: &str = "compartment version shape";
    if let Some(prefix) = name.strip_prefix(version_name::POINT) {
        return read_point(tx, &version_name::point_prefix(prefix)?, read).await;
    }
    if let Ok(Name::Hash(prefix)) = version_name::parse(name) {
        let code = line
            .versions
            .iter()
            .filter(|version| version.hash.starts_with(&prefix))
            .count();
        let rows = bounded_rows(
            tx,
            C_BY_PREFIX,
            vec![Value::Text(prefix.clone())],
            2,
            read.limits.parser.input_bytes,
            read.work,
        )
        .await?;
        if names_a_c(name, code, rows.len())? {
            let row = rows.first().ok_or(StorageError::state(SHAPE))?;
            let [hash, branch] = columns(row, SHAPE)?;
            let hash = text_value(hash, SHAPE)?;
            let branch = text_value(branch, SHAPE)?;
            // The query selects only branches that start with the prefix.
            let owner = super::compartment_branch::compartment_id(&branch)
                .unwrap_or_default()
                .to_owned();
            let commit = tx
                .recorded_version(read.principal, &hash, read.limits, read.work, read.parse)
                .await?;
            return Ok(ReadVersion {
                commit,
                owner: Some(owner),
                point: None,
            });
        }
    }
    let commit = line
        .named_tree(
            tx,
            read.principal,
            Some(name),
            read.limits,
            read.work,
            read.parse,
        )
        .await?;
    Ok(ReadVersion {
        commit,
        owner: None,
        point: None,
    })
}

/// Resolve `point:PREFIX` for a read command to the check-in C of each compartment that
/// the point names (open question j).
/// # Arguments
/// * `tx` - The read transaction.
/// * `prefix` - The prefix, in lowercase hex.
/// * `read` - The ceilings and ledgers.
/// # Returns
/// The version, whose commit is the first member that the SQLite file holds.
/// # Errors
/// Refuses a prefix of no point or of two, a point with no check-in, and a point whose
/// every check-in the SQLite file no longer holds.
async fn read_point(
    tx: &mut WriteTransaction<'_>,
    prefix: &str,
    read: &mut ReadWork<'_>,
) -> Result<ReadVersion, StorageError> {
    let version = tx.point_version(prefix, read.work).await?;
    let mut commits = Vec::new();
    for member in &version.checkins {
        commits.push(if tx.holds_checkin(&member.hash, read.work).await? {
            Ok(tx
                .recorded_version(read.principal, &member.hash, read.limits, read.work, read.parse)
                .await?)
        } else {
            Err(format!(
                "the check-in {} of the compartment {}, which {} names, is unavailable: the SQLite file no longer holds it",
                member.hash, member.name, version.address
            ))
        });
    }
    // The one check-in of the code that the point names. Two or more are refused when a
    // read takes the code.
    let code = match version.code.as_slice() {
        [hash] => Some(if tx.holds_checkin(hash, read.work).await? {
            Ok(tx
                .recorded_version(read.principal, hash, read.limits, read.work, read.parse)
                .await?)
        } else {
            Err(format!(
                "the check-in {hash} of the code, which {} names, is unavailable: the SQLite file no longer holds it",
                version.address
            ))
        }),
        _ => None,
    };
    let first = version
        .checkins
        .iter()
        .zip(&commits)
        .find_map(|(member, commit)| {
            Some((
                Some(member.compartment.clone()),
                commit.as_ref().ok()?.clone(),
            ))
        })
        .or_else(|| Some((None, code.as_ref()?.as_ref().ok()?.clone())));
    let Some((owner, commit)) = first else {
        // A point of two or more check-ins of the code gives no one version of it.
        version.one_code()?;
        return Err(StorageError::state(
            match commits.into_iter().chain(code).find_map(Result::err) {
                Some(words) => words,
                None => format!(
                    "{} names no check-in of a compartment, because no working copy held the bound path; {}",
                    version.address,
                    version.code_words()
                ),
            },
        ));
    };
    Ok(ReadVersion {
        commit,
        owner,
        point: Some(PointRead {
            version,
            commits,
            code,
        }),
    })
}

/// Find each check-in C of one branch whose hash starts with a prefix.
const C_OF_BRANCH: &str = "SELECT CAST(b.uuid AS BLOB) FROM blob b JOIN tagxref x ON x.rid=b.rid AND x.tagid=8 AND x.tagtype>0 JOIN event e ON e.objid=b.rid AND e.type='ci' WHERE substr(b.uuid,1,length(?1))=?1 AND (x.value=?2 OR substr(x.value,1,length(?2)+1)=?2||'/') ORDER BY b.rid LIMIT 2";

/// Resolve the version of `update --compartment NAME` or `checkout --compartment NAME`,
/// a check-in C of the branch of that compartment (point l of the compartment addressing
/// amendment).
///
/// No name, and `tip`, give the tip of its branch. `current` gives the C that the working
/// copy shows. A full hash or a unique prefix gives a C of its branch.
/// # Arguments
/// * `tx` - The transaction.
/// * `command` - The command, for the refusals.
/// * `compartment` - What the working copy shows of the compartment.
/// * `name` - The name, or `None`.
/// * `read` - The ceilings and ledgers.
/// # Returns
/// The C, or `None` when the branch has no C yet, or the working copy shows none and the
/// name is `current`.
/// # Errors
/// Refuses a name of another kind, and a prefix that matches no C of the branch or two.
pub(super) async fn part_version(
    tx: &mut WriteTransaction<'_>,
    command: &str,
    compartment: &ShownCompartment,
    name: Option<&str>,
    read: &mut ReadWork<'_>,
) -> Result<Option<RecordedCommit>, StorageError> {
    const SHAPE: &str = "compartment version shape";
    let part = compartment.name.as_str();
    let hash = match name {
        None | Some("tip") => compartment.tip.clone(),
        Some("current") => return Ok(compartment.shown.clone()),
        Some(name) => {
            version_name::not_a_task(name)?;
            let Ok(Name::Hash(prefix)) = version_name::parse(name) else {
                return Err(StorageError::state(format!(
                    "{command} --compartment {part} takes the hash of a check-in of the compartment {part}, tip or current, not {name:?}; gos v timeline --compartment {part} lists its check-ins. Nothing was changed"
                )));
            };
            let rows = bounded_rows(
                tx,
                C_OF_BRANCH,
                vec![
                    Value::Text(prefix),
                    Value::Text(branch_name(&compartment.id)),
                ],
                2,
                read.limits.parser.input_bytes,
                read.work,
            )
            .await?;
            // A prefix that matches two check-ins of the branch names no single C.
            let [row] = rows.as_slice() else {
                return Err(StorageError::state(format!(
                    "{command} --compartment {part}: {name:?} names no single check-in of the compartment {part}; give more of its hash, and gos v timeline --compartment {part} lists them. Nothing was changed"
                )));
            };
            let [hash] = columns(row, SHAPE)?;
            Some(text_value(hash, SHAPE)?)
        }
    };
    let Some(hash) = hash else {
        return Ok(None);
    };
    if let Some(shown) = compartment
        .shown
        .as_ref()
        .filter(|shown| shown.hash == hash)
    {
        return Ok(Some(shown.clone()));
    }
    // The move writes the working part of the C, and never a captured path.
    tx.recorded_version(read.principal, &hash, read.limits, read.work, read.parse)
        .await
        .map(|commit| Some(super::compartment_branch::working_part(commit)))
}

/// Say whether a hash prefix names a check-in C of a compartment.
/// # Arguments
/// * `name` - The name, for the refusal.
/// * `code` - The count of versions of the code that the prefix matches.
/// * `cs` - The count of check-ins C that it matches, up to 2.
/// # Returns
/// True when it names one C and no version of the code, and false when it names no C,
/// so that the code reads the name.
/// # Errors
/// Refuses a prefix that matches a C and another check-in of any part.
fn names_a_c(name: &str, code: usize, cs: usize) -> Result<bool, StorageError> {
    match (code, cs) {
        (_, 0) => Ok(false),
        (0, 1) => Ok(true),
        _ => Err(StorageError::state(format!(
            "the prefix {name:?} matches more than one check-in of the code and of the compartments; give more of the hash"
        ))),
    }
}

/// Give the date and the receipt of a check-in, which find each other part at its date. A
/// receipt that is NULL or 0, as a stock commit leaves it, finds nothing, because many
/// check-ins share it.
/// # Arguments
/// * `tx` - The read transaction.
/// * `rid` - The RID of the check-in.
/// * `work` - The operation ledger.
/// # Returns
/// The date from `event` and the receipt from `blob`.
/// # Errors
/// Refuses SQL failures.
async fn date_and_receipt(
    tx: &mut WriteTransaction<'_>,
    rid: i64,
    work: &mut Budget,
) -> Result<(Value, Value), StorageError> {
    let rows = bounded_rows(
        tx,
        "SELECT (SELECT mtime FROM event WHERE objid=?1),(SELECT rcvid FROM blob WHERE rid=?1)",
        vec![Value::Integer(rid)],
        1,
        128,
        work,
    )
    .await?;
    // The query gives one row. A check-in with no event row has the date NULL, which
    // finds no other part.
    let row = rows.into_iter().next().unwrap_or_default();
    let [mtime, receipt] = columns(&row, "compartment version date")?;
    Ok((mtime.clone(), receipt.clone()))
}

/// The newest C of the branch of a compartment at the date of a version, or the C that
/// the same commit wrote.
const COMPARTMENT_AT: &str = "SELECT CAST(b.uuid AS BLOB) FROM tagxref x JOIN event e ON e.objid=x.rid AND e.type='ci' JOIN blob b ON b.rid=x.rid WHERE x.tagid=8 AND x.tagtype>0 AND x.value=?1 AND (e.mtime<=?2 OR (?3>0 AND b.rcvid=?3)) ORDER BY e.mtime DESC,b.rid DESC LIMIT 1";

/// The newest check-in of the chain of commits from the head of a working copy back by
/// first parents, at the date of a version. The walk stops at the first one.
const CODE_AT: &str = "WITH RECURSIVE chain(rid,hit) AS (SELECT ?1,(SELECT e.mtime<=?2 OR (?3>0 AND b.rcvid=?3) FROM event e JOIN blob b ON b.rid=e.objid WHERE e.objid=?1) UNION ALL SELECT p.pid,(SELECT e.mtime<=?2 OR (?3>0 AND b.rcvid=?3) FROM event e JOIN blob b ON b.rid=e.objid WHERE e.objid=p.pid) FROM plink p JOIN chain c ON p.cid=c.rid WHERE p.isprim=1 AND c.hit IS NOT 1) SELECT CAST(b.uuid AS BLOB) FROM chain JOIN blob b ON b.rid=chain.rid WHERE chain.hit=1 LIMIT 1";

/// How [`part_at`] reads a compartment at a version that is the head of the working copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AtHead {
    /// At the C that the working copy shows, as `cat -r current` reads it.
    Shown,
    /// At the paired C of the head, as at each other version, so that the answer is the
    /// same in every working copy (WKL-05 of the wikilinks amendment).
    Paired,
}

/// Give the commit of one part for a read command: the code, or one compartment.
///
/// With no version, or with the version that the working copy is at, the code is at the
/// head of the working copy, and a compartment at the C that the working copy shows. With
/// a version of the part, the part is at it.
/// With a version of another part, the part goes by the code card in Gossil alone: the
/// code is at the check-in that a C names, and a compartment at the paired C of a check-in
/// of the code. Over a Git worktree the part is at the date of that version.
///
/// The commit of a compartment holds its captured paths, which `cat` reads. A diff with
/// the working files leaves them out.
///
/// With [`AtHead::Paired`], a version that is the head of the working copy reads each
/// compartment at the paired C of the head, as each other version does, and not at the C that
/// the working copy shows (WKL-05 of the wikilinks amendment).
/// # Arguments
/// * `tx` - The read transaction.
/// * `line` - The versions of the code.
/// * `part` - The compartment, or `None` for the code.
/// * `version` - The version that the command names, if any.
/// * `read` - The ceilings and ledgers.
/// * `head` - How a version that is the head reads a compartment.
/// # Returns
/// The commit, or `None` when the part had no check-in then.
/// # Errors
/// Refuses a check-in that does not parse and SQL failures.
pub(super) async fn part_at(
    tx: &mut WriteTransaction<'_>,
    line: &Line,
    part: Option<&ShownCompartment>,
    version: Option<&ReadVersion>,
    read: &mut ReadWork<'_>,
    head: AtHead,
) -> Result<Option<RecordedCommit>, StorageError> {
    let owner = part.map(|compartment| compartment.id.as_str());
    let Some(version) = version else {
        return match part {
            None => line
                .named_tree(tx, read.principal, None, read.limits, read.work, read.parse)
                .await
                .map(Some),
            Some(compartment) => Ok(compartment.whole()),
        };
    };
    // A point gives each part its member: the code its one check-in of the code, and each
    // compartment its check-in C.
    if let Some(point) = &version.point {
        return match owner {
            Some(id) => point.member(id),
            None => point.code_member(),
        };
    }
    if version.owner.as_deref() == owner {
        return Ok(Some(version.commit.clone()));
    }
    // The version that the working copy is at, such as `current`, reads each compartment
    // at the C that the working copy shows, as no version does.
    if let Some(compartment) = part
        && head == AtHead::Shown
        && version.owner.is_none()
        && line
            .versions
            .get(line.current)
            .is_some_and(|head| head.hash == version.commit.hash)
    {
        return Ok(compartment.whole());
    }
    // In Gossil alone the code card ties the parts (CBR-02, CBR-03): a C gives the code
    // check-in that it names, and a code check-in X gives the paired C of X.
    let card = tx.code_card(version.commit.rid, read.work).await?;
    let by_card = match &card {
        Some((_, kind, _)) => *kind == super::recording_manifest::CardKind::Code,
        // The code has no C, so no ID names a C of it.
        None => {
            tx.has_code_cards(owner.unwrap_or_default(), read.work)
                .await?
        }
    };
    if by_card {
        let code = match &card {
            Some((_, _, code)) => code.clone(),
            None => version.commit.hash.clone(),
        };
        let hash = match part {
            None => Some(code),
            Some(compartment) => {
                let rid = tx.checkin_rid(&code, read.work).await?;
                tx.paired_c(&compartment.id, (rid, &code), i64::MAX, read.work)
                    .await?
                    .map(|(_, hash)| hash)
            }
        };
        let Some(hash) = hash else {
            return Ok(None);
        };
        if hash == line.walk.shared.hash {
            return Ok(Some(line.walk.shared.clone()));
        }
        return tx
            .recorded_version(read.principal, &hash, read.limits, read.work, read.parse)
            .await
            .map(Some);
    }
    let (date, receipt) = date_and_receipt(tx, version.commit.rid, read.work).await?;
    let width = read.limits.parser.input_bytes;
    let rows = match part {
        Some(compartment) => {
            bounded_rows(
                tx,
                COMPARTMENT_AT,
                vec![Value::Text(branch_name(&compartment.id)), date, receipt],
                1,
                width,
                read.work,
            )
            .await?
        }
        None => {
            let head = line.versions[line.current].rid;
            bounded_rows(
                tx,
                CODE_AT,
                vec![Value::Integer(head), date, receipt],
                1,
                width,
                read.work,
            )
            .await?
        }
    };
    let Some(row) = rows.first() else {
        return Ok(None);
    };
    let [hash] = columns(row, "compartment part shape")?;
    let hash = text_value(hash, "compartment part shape")?;
    if hash == line.walk.shared.hash {
        return Ok(Some(line.walk.shared.clone()));
    }
    tx.recorded_version(read.principal, &hash, read.limits, read.work, read.parse)
        .await
        .map(Some)
}

/// Give the name of the compartment of a branch, for a check-in of the timeline.
/// # Arguments
/// * `branch` - The branch of the check-in.
/// * `names` - The registry ID and the name of each native compartment.
/// # Returns
/// The name of the compartment, or `None` for a branch of the code.
pub(super) fn compartment_of(branch: Option<&str>, names: &[(String, String)]) -> Option<String> {
    let id = super::compartment_branch::compartment_id(branch?)?;
    Some(
        names
            .iter()
            .find(|(known, _)| known == id)
            .map_or_else(|| id.to_owned(), |(_, name)| name.clone()),
    )
}

/// What `status` reports of one compartment of a working copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompartmentStatus {
    /// The name of the compartment.
    pub name: String,
    /// The check-in C that the working copy shows, or `None` before it shows one.
    pub shown: Option<String>,
    /// The C that the working copy should show: the paired C of the head in Gossil alone,
    /// or the tip of the one branch of the compartment over a Git worktree. `None` when
    /// there is no such C.
    pub tip: Option<String>,
    /// Why the working copy keeps the compartment at the C that it shows, when it is
    /// behind the tip and cannot take it in.
    pub held: Option<String>,
    /// Each tracked working file of the compartment and its state, in path order.
    pub changes: Vec<TrackedChange>,
    /// Each working file whose bytes `gos v purge` removed from the C that the working
    /// copy shows, with the time of the purge, in path order. The working copy holds no row and no
    /// working file of it. Status leaves out a path that it also prints a row of, as code
    /// or as a pending add.
    pub purged: Vec<(String, String)>,
}

/// What `status` reports of a working copy, for the code and each compartment that the
/// command covers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckoutStatus {
    /// Each tracked path of the code and its state, in path order, or `None` when the
    /// command covers one compartment only.
    pub code: Option<Vec<TrackedChange>>,
    /// Each native compartment that the command covers, in the order of its registry ID.
    pub compartments: Vec<CompartmentStatus>,
    /// The note of a read that leaves the compartments out, because the proof refuses
    /// their state.
    pub note: Option<String>,
}

impl LocalOwnerRepository {
    /// Classify the tracked paths of a working copy by part, as `status` lists them, and
    /// change nothing.
    ///
    /// It classifies each path as [`Self::checkout_changes`] does, but reads only the
    /// working files of the parts that `compartment` covers. For each compartment it gives
    /// the C that the working copy shows, its target, and why the working copy keeps
    /// another C, by the rule of a commit. The target is the paired C of the head in
    /// Gossil alone, and the tip of the one branch over a Git worktree. It runs in one read snapshot.
    /// # Arguments
    /// * `checkout` - Exact admitted checkout identity.
    /// * `hash_every_file` - Read and hash every file whose size equals its record.
    /// * `compartment` - The value of `--compartment`, or `None` for every part.
    /// * `limits` - Native content ceilings of one file and parser ceilings of one
    ///   artifact.
    /// * `tracking` - Path, descriptor and one-file working-byte ceilings.
    /// # Returns
    /// The paths of the code and of each compartment.
    /// # Errors
    /// The refusals of [`Self::checkout_changes`] and of
    /// `WriteTransaction::read_scope`.
    pub async fn checkout_status(
        &mut self,
        checkout: &str,
        hash_every_file: bool,
        compartment: Option<&str>,
        limits: AdmissionLimits,
        tracking: super::TrackingLimits,
    ) -> Result<CheckoutStatus, StorageError> {
        let (content, mut work, mut parse) = super::verification::proof_ledgers(limits)?;
        let largest = tracking
            .retained_bytes
            .min(u64::from(content.max_output_bytes));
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
            let view = tx
                .read_checkout_view_budgeted(&self.principal, checkout, &mut work)
                .await?;
            let scope = tx.read_scope("status", compartment, &mut work).await?;
            let ReadParts { shown, scope, note } = read_parts(
                &mut tx,
                &self.principal,
                checkout,
                scope,
                limits,
                (&mut work, &mut parse),
            )
            .await?;
            let classified = tx
                .classify_scoped(
                    checkout,
                    &view.registered_root,
                    (hash_every_file, largest),
                    tracking,
                    &mut work,
                    &|owner| scope.covers(owner),
                )
                .await?;
            if let Some(full) = classified.unreadable {
                return Err(super::tracking::capture::cannot_open(&full));
            }
            let code_paths = tx.code_paths(checkout, tracking, &mut work).await?;
            // The paths whose rows status prints: a row of the code only when the scope
            // covers the code.
            let mut tracked = tx.owned_paths(checkout, tracking, &mut work).await?;
            if scope.covers(None) {
                tracked.extend(code_paths.iter().cloned());
            }
            let rows: Vec<(TrackedChange, Option<String>)> = classified
                .changes
                .into_iter()
                .zip(classified.owners)
                .collect();
            let code = (scope.covers(None)).then(|| {
                rows.iter()
                    .filter(|(_, owner)| owner.is_none())
                    .map(|(change, _)| change.clone())
                    .collect()
            });
            let mut compartments = Vec::new();
            for part in shown.iter().filter(|part| scope.covers(Some(&part.id))) {
                let shown_hash = part.shown.as_ref().map(|commit| commit.hash.clone());
                let held = match &part.tip {
                    Some(tip) if shown_hash.as_ref() != Some(tip) => {
                        let tip = super::compartment_branch::working_part(
                            tx.recorded_version(
                                &self.principal,
                                tip,
                                limits,
                                &mut work,
                                &mut parse,
                            )
                            .await?,
                        );
                        super::take_in::held_back(part, &tip, &code_paths)
                            .and_then(|stays| stays.held)
                    }
                    _ => None,
                };
                // By the rule of a purged working file (`purge_time` of `purge.rs`), status
                // names it only when no row of the working copy tracks the path, as code or
                // as a pending add. Otherwise status prints that row for the path.
                let mut purged = Vec::with_capacity(part.purged.len());
                for file in &part.purged {
                    if let Some(at) = tx.purge_time(file).await?
                        && !tracked.contains(&file.path)
                    {
                        purged.push((file.path.clone(), at));
                    }
                }
                compartments.push(CompartmentStatus {
                    name: part.name.clone(),
                    purged,
                    shown: shown_hash,
                    tip: part.tip.clone(),
                    held,
                    changes: rows
                        .iter()
                        .filter(|(_, owner)| owner.as_deref() == Some(part.id.as_str()))
                        .map(|(change, _)| change.clone())
                        .collect(),
                });
            }
            Ok(CheckoutStatus {
                code,
                compartments,
                note,
            })
        }
        .await;
        let result = tx.record(result);
        tx.commit().await?;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A prefix names a C only when it matches one C and no version of the code.
    #[test]
    fn a_prefix_names_a_c_only_alone() {
        assert!(!names_a_c("abcd", 0, 0).unwrap());
        assert!(!names_a_c("abcd", 1, 0).unwrap());
        assert!(names_a_c("abcd", 0, 1).unwrap());
        for (code, cs) in [(1, 1), (0, 2), (3, 2)] {
            let error = names_a_c("abcd", code, cs).unwrap_err().to_string();
            assert!(error.contains("matches more than one check-in"), "{error}");
        }
    }

    /// A C of the same receipt matches a version dated before it, and a receipt that is
    /// NULL or 0, as a stock commit leaves it, matches nothing. Each other C matches by its
    /// date only.
    #[test]
    fn a_receipt_of_null_or_0_finds_no_c() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let database = libsql::Builder::new_local(":memory:")
                .build()
                .await
                .unwrap();
            let connection = database.connect().unwrap();
            connection
                .execute_batch(
                    "CREATE TABLE blob(rid INTEGER PRIMARY KEY,rcvid,uuid TEXT);
                     CREATE TABLE event(objid INTEGER,type TEXT,mtime REAL);
                     CREATE TABLE tagxref(rid INTEGER,tagid INTEGER,tagtype INTEGER,value TEXT);
                     INSERT INTO blob VALUES(1,5,'c1'),(2,NULL,'c2'),(3,0,'c3');
                     INSERT INTO event VALUES(1,'ci',10.0),(2,'ci',20.0),(3,'ci',30.0);
                     INSERT INTO tagxref VALUES(1,8,1,'b'),(2,8,1,'b'),(3,8,1,'b');",
                )
                .await
                .unwrap();
            let at = |date: f64, receipt: libsql::Value| {
                let connection = connection.clone();
                async move {
                    let mut rows = connection
                        .query(
                            COMPARTMENT_AT,
                            vec![
                                libsql::Value::Text("b".into()),
                                libsql::Value::Real(date),
                                receipt,
                            ],
                        )
                        .await
                        .unwrap();
                    rows.next()
                        .await
                        .unwrap()
                        .map(|row| String::from_utf8(row.get::<Vec<u8>>(0).unwrap()).unwrap())
                }
            };
            assert_eq!(
                at(5.0, libsql::Value::Integer(5)).await.as_deref(),
                Some("c1")
            );
            assert_eq!(at(5.0, libsql::Value::Null).await, None);
            assert_eq!(at(5.0, libsql::Value::Integer(0)).await, None);
            assert_eq!(at(25.0, libsql::Value::Null).await.as_deref(), Some("c2"));
            assert_eq!(
                at(25.0, libsql::Value::Integer(0)).await.as_deref(),
                Some("c2")
            );
        });
    }

    /// A point covers the parts that it names, refuses `--compartment main` with no check-in
    /// of the code and a compartment that it does not name, and refuses a read that leaves the compartments
    /// out. A member that the SQLite file no longer holds refuses its part only.
    #[test]
    fn a_point_covers_its_compartments() {
        use super::super::change_at::PointCheckin;
        let commit = |hash: &str| RecordedCommit {
            rid: 1,
            hash: hash.into(),
            date: Vec::new(),
            julian: 0.0,
            receipt: 0,
            files: Vec::new(),
            parents: Vec::new(),
        };
        let member = |id: &str, name: &str| PointCheckin {
            compartment: id.into(),
            name: name.into(),
            hash: format!("{id}hash"),
        };
        let version = ReadVersion {
            commit: commit("ahash"),
            owner: Some("a".into()),
            point: Some(PointRead {
                version: PointVersion {
                    address: "point:abcdef0123".into(),
                    oid: Some("09a6".into()),
                    checkins: vec![member("a", "agent"), member("b", "notes")],
                    code: Vec::new(),
                },
                commits: vec![Ok(commit("ahash")), Err("gone".into())],
                code: None,
            }),
        };
        let plain = ReadVersion {
            commit: commit("c"),
            owner: None,
            point: None,
        };
        assert!(
            point_parts("cat", &ReadScope::Every, None, &[Some(&plain), None])
                .unwrap()
                .is_none()
        );
        let parts = point_parts(
            "diff",
            &ReadScope::Every,
            None,
            &[Some(&plain), Some(&version)],
        )
        .unwrap()
        .unwrap();
        assert_eq!(parts.ids.into_iter().collect::<Vec<_>>(), ["a", "b"]);
        assert!(!parts.code);
        let error = point_parts("cat", &ReadScope::Code, None, &[Some(&version)]).unwrap_err();
        assert!(
            error
                .to_string()
                .starts_with("cat --compartment main: a point names no check-in of the code; its code is the Git commit 09a6"),
            "{error}"
        );
        let other = ReadScope::One {
            id: "c".into(),
            name: "other".into(),
        };
        let error = point_parts("cat", &other, None, &[Some(&version)]).unwrap_err();
        assert!(
            error.to_string().ends_with(
                "no point names a check-in of the compartment other. point:abcdef0123 names a check-in of: agent, notes"
            ),
            "{error}"
        );
        // Of two points, one that names the compartment is enough.
        let agent_only = ReadVersion {
            commit: commit("ahash"),
            owner: Some("a".into()),
            point: Some(PointRead {
                version: PointVersion {
                    address: "point:0123abcdef".into(),
                    oid: None,
                    checkins: vec![member("a", "agent")],
                    code: Vec::new(),
                },
                commits: vec![Ok(commit("ahash"))],
                code: None,
            }),
        };
        let notes = ReadScope::One {
            id: "b".into(),
            name: "notes".into(),
        };
        let parts = point_parts("diff", &notes, None, &[Some(&agent_only), Some(&version)])
            .unwrap()
            .unwrap();
        assert_eq!(parts.ids.into_iter().collect::<Vec<_>>(), ["a", "b"]);
        let error = point_parts(
            "diff",
            &notes,
            None,
            &[Some(&agent_only), Some(&agent_only)],
        )
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("no point names a check-in of the compartment notes"),
            "{error}"
        );
        let error =
            point_parts("cat", &ReadScope::Every, Some("NOTE"), &[Some(&version)]).unwrap_err();
        assert!(error.to_string().ends_with(": NOTE"), "{error}");
        let point = version.point.as_ref().unwrap();
        assert_eq!(point.member("a").unwrap().unwrap().hash, "ahash");
        assert_eq!(point.member("b").err().unwrap().to_string(), "gone");
        assert!(point.member("c").unwrap().is_none());
        // A point with no check-in of the code reads no code.
        assert!(point.code_member().unwrap().is_none());
        // A point written by hand may name two check-ins of one compartment, which a version
        // name does not read.
        let mut twice = PointRead {
            version: point.version.clone(),
            commits: vec![Ok(commit("ahash")), Ok(commit("ahash"))],
            code: None,
        };
        twice.version.checkins[1] = member("a", "agent");
        twice.version.checkins[1].hash = "otherhash".into();
        let error = twice.member("a").err().unwrap().to_string();
        assert_eq!(
            error,
            "point:abcdef0123 names 2 check-ins of the compartment agent, so it names no one version of it; give -r HASH with one of: ahash, otherhash"
        );
        // One check-in of the code, as `gos v commit --change` writes, is the code of the
        // point. Two or more name no one version of the code.
        twice.version.code.push("codehash".into());
        twice.code = Some(Ok(commit("codehash")));
        assert_eq!(twice.code_member().unwrap().unwrap().hash, "codehash");
        let coded = ReadVersion {
            commit: commit("ahash"),
            owner: Some("a".into()),
            point: Some(twice),
        };
        let parts = point_parts("cat", &ReadScope::Code, None, &[Some(&coded)])
            .unwrap()
            .unwrap();
        assert!(parts.code && parts.names(None));
        let mut twice = coded.point.unwrap();
        twice.code = Some(Err("the code is gone".into()));
        assert_eq!(
            twice.code_member().err().unwrap().to_string(),
            "the code is gone"
        );
        twice.version.code.push("otherhash".into());
        let error = twice.code_member().err().unwrap().to_string();
        assert_eq!(
            error,
            "point:abcdef0123 names 2 check-ins of the code, so it names no one version of it; give -r HASH with one of: codehash, otherhash"
        );
        twice.code = None;
        let coded = ReadVersion {
            commit: commit("ahash"),
            owner: Some("a".into()),
            point: Some(twice),
        };
        let error = point_parts("cat", &ReadScope::Every, Some("NOTE"), &[Some(&coded)])
            .unwrap_err()
            .to_string();
        assert!(error.ends_with(": NOTE"), "{error}");
    }

    /// Each scope covers its parts.
    #[test]
    fn each_scope_covers_its_parts() {
        let one = ReadScope::One {
            id: "a".into(),
            name: "agent".into(),
        };
        assert!(ReadScope::Every.covers(None) && ReadScope::Every.covers(Some("a")));
        assert!(ReadScope::Code.covers(None) && !ReadScope::Code.covers(Some("a")));
        assert!(!one.covers(None) && one.covers(Some("a")) && !one.covers(Some("b")));
    }

    /// A branch of a compartment gives its name, or its ID when no compartment holds it,
    /// and each other branch gives none.
    #[test]
    fn a_branch_names_its_compartment() {
        let names = vec![(
            "klmnopqrstuvwxyzklmnopqrstuvwxyz".to_owned(),
            "agent".to_owned(),
        )];
        assert_eq!(
            compartment_of(
                Some("gossil-compartment/klmnopqrstuvwxyzklmnopqrstuvwxyz/trunk"),
                &names
            )
            .as_deref(),
            Some("agent")
        );
        assert_eq!(
            compartment_of(
                Some("gossil-compartment/zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz"),
                &names
            )
            .as_deref(),
            Some("zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz")
        );
        assert_eq!(compartment_of(Some("trunk"), &names), None);
        assert_eq!(compartment_of(None, &names), None);
    }
}
