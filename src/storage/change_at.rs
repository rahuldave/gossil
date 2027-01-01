//! Read the points that name a Git commit, a check-in or a task, and resolve the version
//! name `point:PREFIX` to the members of one point.
//!
//! `gos v change show --at REF` calls [`LocalOwnerRepository::points_at`]. REF is `git:OID`,
//! `checkin:HASH`, `task:ID` or a bare hexadecimal prefix (section "What 'the same commit'
//! means to a user" of the compartment addressing amendment). A prefix must name one Git
//! commit or one check-in that a point names. A bare prefix that matches a Git commit and a
//! check-in is refused, and the refusal gives both prefixed forms. The call reads in one
//! snapshot and writes no row.
//!
//! `update`, `checkout`, `cat`, `diff` and `fork` resolve `point:PREFIX` through
//! `WriteTransaction::point_version`, which gives the Git commit of the version of the point,
//! its check-ins of the code and the check-in C of each compartment that it names.
//!
//! One rule, the macro `code_of`, gives the code of a point. The code is each check-in member
//! of the code, or, when the point has none, the check-in of each version of the native
//! history.
//! `point:PREFIX`, `checkin:HASH`, a bare prefix and `task list --branch` read it. A native
//! version is never a Git commit, so `git:OID` finds only a version of a Git source.
//!
//! A check-in C of a point whose bytes the SQLite file lacks, and a working file of a C that
//! `gos v purge` removed, read as unavailable.
//!
//! `gos i task list --branch NAME` calls [`LocalOwnerRepository::tasks_on_branch`]. It reads
//! the rows of `g_change_point` that `points_at` reads, with the same rule of a live point, and
//! finds each task whose live point has a check-in of the code on the branch NAME.
//!
//! ## Recommendations
//! Keep each lookup on the derived rows of `g_change_point` and `g_change_commit`, which the
//! full proof compares with the records.
use super::change_bind::{ALL_POINTS, PointEntry};
use super::change_store::{text, texts};
use super::recorded_history::{bounded_rows, bounded_scalar};
use super::{
    AdmissionLimits, IssueLimits, IssueTicket, LocalOwnerRepository, ParseWork, StorageError,
};
use crate::storage::{WriteTransaction, content::Budget, policy::Principal};
use libsql::Value;

/// Test that the point `p` is no withdrawal.
///
/// [`POINTS_NAMING`], [`POINT_PREFIX`] and [`TASKS_ON_BRANCH`] share this one rule.
macro_rules! no_withdrawal {
    () => {
        "NOT EXISTS(SELECT 1 FROM g_change_supersedes s WHERE s.scope_key='combined' AND s.successor=p.payload_hash)"
    };
}

/// Query a withdrawal of the point `p`.
///
/// [`POINT_PREFIX`] and [`TASKS_ON_BRANCH`] share this one rule.
macro_rules! withdrawn {
    () => {
        "SELECT 1 FROM g_change_supersedes w WHERE w.scope_key='combined' AND w.predecessor=p.payload_hash"
    };
}

/// Test that the row of a point is a check-in member of the code, one that names no
/// declared compartment.
///
/// The macro takes the alias of the row. `code_of!` alone uses it.
macro_rules! code_checkin {
    ($row:literal) => {
        concat!(
            $row,
            ".member_kind='checkin' AND NOT EXISTS(SELECT 1 FROM g_compartment g WHERE g.compartment_id=",
            $row,
            ".compartment_id AND g.declaration_payload IS NOT NULL)"
        )
    };
}

/// Select the check-ins of the code of the point whose payload hash is `$point`: each
/// check-in member of the code, or, when the point has none, the check-in of each version of
/// the native history that it names.
///
/// The macro is the one rule of the code of a point. [`CODE_MEMBERS`], and so `point:PREFIX`,
/// [`CHECKIN_PREFIX`], [`POINTS_NAMING`] and [`TASKS_ON_BRANCH`] share it. The commit of a
/// native version is a check-in of the code (`check_native_version` of `change_store.rs`). A
/// Git commit is no check-in of the code, so a version of a Git source never counts.
macro_rules! code_of {
    ($point:literal) => {
        concat!(
            "SELECT k.member_ref FROM g_change_point k WHERE k.scope_key='combined' AND k.payload_hash=",
            $point,
            " AND ",
            code_checkin!("k"),
            " UNION SELECT m.oid FROM g_change_point v JOIN g_change_commit m ON m.scope_key='combined' AND m.payload_hash=v.member_ref AND m.backend='native' WHERE v.scope_key='combined' AND v.payload_hash=",
            $point,
            " AND v.member_kind='version' AND NOT EXISTS(SELECT 1 FROM g_change_point q WHERE q.scope_key='combined' AND q.payload_hash=",
            $point,
            " AND ",
            code_checkin!("q"),
            ")"
        )
    };
}

/// Find the Git commits that a point names whose ID starts with a prefix.
const GIT_PREFIX: &str = "SELECT DISTINCT c.oid FROM g_change_commit c JOIN g_change_point p ON p.scope_key='combined' AND p.member_kind='version' AND p.member_ref=c.payload_hash WHERE c.scope_key='combined' AND c.backend='git' AND substr(c.oid,1,length(?1))=?1 ORDER BY 1 LIMIT 8";

/// Find the check-ins that a point names whose hash starts with a prefix: each check-in
/// member, and each check-in of a native version that is the code of its point by
/// `code_of!`.
const CHECKIN_PREFIX: &str = concat!(
    "SELECT member_ref FROM g_change_point WHERE scope_key='combined' AND member_kind='checkin' AND substr(member_ref,1,length(?1))=?1 UNION SELECT c.oid FROM g_change_commit c JOIN g_change_point p ON p.scope_key='combined' AND p.member_kind='version' AND p.member_ref=c.payload_hash WHERE c.scope_key='combined' AND c.backend='native' AND substr(c.oid,1,length(?1))=?1 AND c.oid IN(",
    code_of!("p.payload_hash"),
    ") ORDER BY 1 LIMIT 8"
);

/// Find each point that names a member, with its change, in the order of its carrier. A
/// version member names the payload of the version, so a Git commit finds its versions
/// first. A check-in finds each point that names it as a member, and each point whose code
/// is the check-in of its native version by `code_of!`.
const POINTS_NAMING: &str = concat!(
    "SELECT p.payload_hash,p.change_key FROM g_change_point p JOIN g_change_record r ON r.scope_key='combined' AND r.payload_hash=p.payload_hash AND r.record_kind='change_point' JOIN blob b ON b.uuid=r.carrier_hash WHERE p.scope_key='combined' AND ",
    no_withdrawal!(),
    " AND ((?1<>'version' AND p.member_kind=?1 AND p.member_ref=?2) OR (?1<>'state' AND p.member_kind='version' AND p.member_ref IN (SELECT c.payload_hash FROM g_change_commit c WHERE c.scope_key='combined' AND c.oid=?2 AND c.backend=CASE ?1 WHEN 'version' THEN 'git' ELSE 'native' END) AND (?1='version' OR ?2 IN(",
    code_of!("p.payload_hash"),
    ")))) GROUP BY p.payload_hash ORDER BY min(b.rid)"
);

/// Find the points, but no withdrawal, whose payload hash starts with a prefix, and say for
/// each whether a withdrawal names it.
const POINT_PREFIX: &str = concat!(
    "SELECT DISTINCT payload_hash,EXISTS(",
    withdrawn!(),
    ") FROM g_change_point p WHERE scope_key='combined' AND substr(payload_hash,1,length(?1))=?1 AND ",
    no_withdrawal!(),
    " ORDER BY 1 LIMIT 2"
);

/// Find the points, but no withdrawal, whose payload hash starts with a prefix, with the
/// change of each and whether a withdrawal names it, for a link `point:PREFIX`. It reads up
/// to nine rows, so that a refusal can list eight and show that there are more.
///
/// The prefix is lowercase hex, and so is each payload hash. So a hash starts with the prefix
/// when it sorts at or after the prefix and before the prefix followed by `g`. The query reads
/// that range of the primary key, and does not scan every point.
pub(super) const POINT_CANDIDATES: &str = concat!(
    "SELECT payload_hash,EXISTS(",
    withdrawn!(),
    "),min(change_key) FROM g_change_point p WHERE scope_key='combined' AND payload_hash>=?1 AND payload_hash<?1||'g' AND ",
    no_withdrawal!(),
    " GROUP BY payload_hash ORDER BY 1 LIMIT 9"
);

/// Read the check-in members of one point that are check-ins C of a native compartment,
/// with the name of each compartment, by name. The row `main` of `g_compartment`, which
/// has no declaration, names the code.
const CHECKIN_MEMBERS: &str = "SELECT p.member_ref,coalesce(p.compartment_id,''),coalesce((SELECT g.name FROM g_compartment g WHERE g.compartment_id=p.compartment_id ORDER BY g.scope_key LIMIT 1),p.compartment_id,'') FROM g_change_point p WHERE p.scope_key='combined' AND p.payload_hash=?1 AND p.member_kind='checkin' AND EXISTS(SELECT 1 FROM g_compartment g WHERE g.compartment_id=p.compartment_id AND g.declaration_payload IS NOT NULL) ORDER BY 3,1";

/// Read the check-ins of the code of one point, by `code_of!`.
const CODE_MEMBERS: &str = concat!(code_of!("?1"), " ORDER BY 1");

/// Read the Git commit of the version of one point.
const POINT_COMMIT: &str = "SELECT c.oid FROM g_change_point p JOIN g_change_commit c ON c.scope_key='combined' AND c.backend='git' AND c.payload_hash=p.member_ref WHERE p.scope_key='combined' AND p.payload_hash=?1 AND p.member_kind='version' ORDER BY 1 LIMIT 1";

/// Say whether the SQLite file holds the bytes of an artifact.
const HELD: &str = "SELECT count(*) FROM blob WHERE uuid=?1 AND size>=0";

/// Say whether a check-in of the code holds the branch name ?1, in the scope ?2: 0 for
/// either scope, 1 for a public check-in and 2 for a private one. A branch of a compartment
/// is no branch of the code (CBR-01).
const CODE_BRANCH: &str = "SELECT EXISTS(SELECT 1 FROM tagxref x WHERE x.tagid=(SELECT tagid FROM tag WHERE tagname='branch') AND x.tagtype>0 AND x.value=?1 AND x.value NOT GLOB 'gossil-compartment/*' AND (?2=0 OR EXISTS(SELECT 1 FROM private p WHERE p.rid=x.rid)=?2-1))";

/// Find the task of each live point whose code, by `code_of!`, holds a check-in on the
/// branch ?1, in the scope ?2 of [`CODE_BRANCH`].
///
/// The row `p` names the task. `CROSS JOIN` keeps `p` the outer loop, so `code_of!` runs
/// once for each point, and not once for each check-in of the branch and each point. Each
/// test of a withdrawal reads one index of `g_change_supersedes`. The rule of `code_of!`
/// leaves out a declared compartment. The test of a declared compartment is defence in depth,
/// because [`CODE_BRANCH`] already refuses a name of a branch of a compartment.
const TASKS_ON_BRANCH: &str = concat!(
    "SELECT DISTINCT p.member_ref FROM g_change_point p CROSS JOIN blob b ON b.uuid IN(",
    code_of!("p.payload_hash"),
    ") CROSS JOIN tagxref x ON x.rid=b.rid AND x.tagtype>0 AND x.tagid=(SELECT tagid FROM tag WHERE tagname='branch') WHERE p.scope_key='combined' AND p.member_kind='state' AND x.value=?1 AND (?2=0 OR EXISTS(SELECT 1 FROM private v WHERE v.rid=b.rid)=?2-1) AND ",
    no_withdrawal!(),
    " AND NOT EXISTS(",
    withdrawn!(),
    ") ORDER BY 1"
);

/// [`LocalOwnerRepository::tasks_on_branch`] gives the tasks of the list and the tasks that it
/// found on the branch, or the message that no branch of the code holds the name.
#[derive(Clone, Debug, PartialEq)]
pub enum BranchTasks {
    /// A branch of the code holds the name.
    Tasks {
        /// Each issue of the SQLite file, as [`LocalOwnerRepository::list_private_issues`]
        /// reads it, in the same snapshot.
        tickets: Vec<IssueTicket>,
        /// The full Gest ID of each task that a live point names beside a check-in of the code
        /// on that branch.
        on: std::collections::BTreeSet<String>,
    },
    /// No branch of the code holds the name, and the string is the message that says so.
    NoBranch(String),
}

/// Check the name of `gos i task list --branch NAME` before any read.
///
/// The check reads no SQLite file, so a CLI runs it before it opens one.
/// # Arguments
/// * `name` - The branch name, with `private:` or `shared:` before it, or none.
/// # Returns
/// `None` for a name that the read takes, or the words that say that the name names no
/// branch, for an empty name and for a name over 255 bytes.
/// # Errors
/// Refuses a prefix other than `private:` and `shared:` with status 69.
/// # Examples
/// ```
/// use gossil::storage::check_branch_tasks_name;
/// assert_eq!(check_branch_tasks_name("private:B").unwrap(), None);
/// assert!(check_branch_tasks_name("").unwrap().is_some());
/// assert!(check_branch_tasks_name("bad:B").is_err());
/// ```
pub fn check_branch_tasks_name(name: &str) -> Result<Option<String>, StorageError> {
    match super::branches::branch_name(name) {
        Ok(_) => Ok(None),
        Err(error) if crate::storage::unsupported(&error) => Err(error),
        Err(error) => Ok(Some(error.to_string())),
    }
}

/// What `gos v change show --at` looks up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AtRef<'a> {
    /// A Git commit by its ID or a prefix of it, in lowercase hex, for `git:OID`.
    Git(&'a str),
    /// A check-in by its hash or a prefix of it, in lowercase hex, for `checkin:HASH`.
    Checkin(&'a str),
    /// A task by its full Gest ID, for `task:ID`.
    Task(&'a str),
    /// A prefix of a Git commit or of a check-in, in lowercase hex.
    Bare(&'a str),
}

/// One point that names the member that REF gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PointAt {
    /// The key of the change of the point.
    pub change: String,
    /// The point, with every member.
    pub point: PointEntry,
    /// Each check-in member, and each native version that is the code of the point, that is
    /// unavailable, with the words that say why: the SQLite file no longer holds it, or
    /// `gos v purge` removed a working file of it.
    pub unavailable: Vec<(String, String)>,
}

/// What [`LocalOwnerRepository::points_at`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PointsAt {
    /// REF names one member, and these points name it.
    Found {
        /// The full form of REF, such as `git:OID`.
        name: String,
        /// Each point that names it, in the order of its carrier.
        points: Vec<PointAt>,
    },
    /// No point names a member that REF gives.
    NoMatch,
    /// Only withdrawn points name the member that REF gives. The variant holds the address and
    /// the change of each, in the order of its carrier.
    Withdrawn(Vec<(String, String)>),
    /// REF matches two or more members, each in its prefixed form, up to eight of each
    /// kind.
    Many(Vec<String>),
}

/// One check-in C that a point names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PointCheckin {
    /// The registry ID of the compartment.
    pub(super) compartment: String,
    /// The name of the compartment.
    pub(super) name: String,
    /// The full hash of the check-in.
    pub(super) hash: String,
}

/// The members of the point that `point:PREFIX` names, for a version name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PointVersion {
    /// The name as given, `point:PREFIX`.
    pub(super) address: String,
    /// The Git commit of the version of the point, if any.
    pub(super) oid: Option<String>,
    /// Each check-in C, by the name of its compartment. A point written by hand may name
    /// two or more of one compartment.
    pub(super) checkins: Vec<PointCheckin>,
    /// The hash of each check-in of the code of the point, by `code_of!`: each check-in
    /// member of the code, or else the check-in of each native version. A version name
    /// `point:PREFIX` reads the code of a point that has exactly one, such as a point of
    /// `gos v commit --change` or of `gos v change link --version HASH` of a check-in.
    pub(super) code: Vec<String>,
}

impl PointVersion {
    /// Give the names of the compartments of the point, for a refusal.
    /// # Returns
    /// The names, joined by commas, or `none`.
    pub(super) fn names(&self) -> String {
        if self.checkins.is_empty() {
            return "none".to_owned();
        }
        let mut names: Vec<&str> = self
            .checkins
            .iter()
            .map(|member| member.name.as_str())
            .collect();
        names.dedup();
        names.join(", ")
    }

    /// Give the words of the code of the point, for a refusal.
    /// # Returns
    /// The words that name the Git commit of the version and each check-in of the code, or
    /// that say the point names no version of the code.
    pub(super) fn code_words(&self) -> String {
        let mut words: Vec<String> = self
            .oid
            .iter()
            .map(|oid| format!("its code is the Git commit {oid}, which Git holds"))
            .collect();
        for hash in &self.code {
            words.push(format!(
                "it names the check-in {hash} of the code, which -r {hash} reads"
            ));
        }
        if words.is_empty() {
            return "the point names no version of the code".to_owned();
        }
        words.join("; ")
    }

    /// Give the words that say why a version name reads no check-in of the code.
    /// # Returns
    /// The words after `the point`.
    pub(super) fn no_code(&self) -> &'static str {
        if self.code.is_empty() {
            "names no check-in of the code"
        } else {
            "names two or more check-ins of the code, so it gives no one version of the code"
        }
    }

    /// Refuse a point that names two or more check-ins of the code, when a read takes the
    /// code.
    /// # Returns
    /// Success when the point names at most one.
    /// # Errors
    /// Refuses two or more, and names each hash.
    pub(super) fn one_code(&self) -> Result<(), StorageError> {
        if self.code.len() < 2 {
            return Ok(());
        }
        Err(StorageError::state(format!(
            "{} names {} check-ins of the code, so it names no one version of it; give -r HASH with one of: {}",
            self.address,
            self.code.len(),
            self.code.join(", ")
        )))
    }

    /// Refuse the selection of a compartment of which the point names two or more check-ins.
    /// # Arguments
    /// * `id` - The registry ID of the compartment.
    /// # Returns
    /// Success when the point names at most one check-in of the compartment.
    /// # Errors
    /// Refuses two or more, and names each hash.
    pub(super) fn one_of(&self, id: &str) -> Result<(), StorageError> {
        let held: Vec<&PointCheckin> = self
            .checkins
            .iter()
            .filter(|member| member.compartment == id)
            .collect();
        match held.as_slice() {
            [first, _, ..] => Err(StorageError::state(format!(
                "{} names {} check-ins of the compartment {}, so it names no one version of it; give -r HASH with one of: {}",
                self.address,
                held.len(),
                first.name,
                held.iter()
                    .map(|member| member.hash.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))),
            _ => Ok(()),
        }
    }
}

impl WriteTransaction<'_> {
    /// Resolve `point:PREFIX` to the members of one point.
    /// # Arguments
    /// * `prefix` - The prefix, in lowercase hex, which `version_name::point_prefix` checked.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The point.
    /// # Errors
    /// Refuses a prefix of no point and of two, and SQL failures.
    pub(super) async fn point_version(
        &mut self,
        prefix: &str,
        work: &mut Budget,
    ) -> Result<PointVersion, StorageError> {
        let address = format!("point:{prefix}");
        let found = bounded_rows(
            self,
            POINT_PREFIX,
            vec![Value::Text(prefix.into())],
            2,
            256,
            work,
        )
        .await?;
        let payload = match found.as_slice() {
            [one] => {
                if one.get(1) == Some(&Value::Integer(1)) {
                    return Err(StorageError::state(format!(
                        "{address} is withdrawn, so it names no version; gos v change show --at REF lists the live points"
                    )));
                }
                text(one.first())?
            }
            [] => {
                return Err(StorageError::state(format!(
                    "no point has the address {address}; gos v change show --at REF lists the points that name a Git commit, a check-in or a task"
                )));
            }
            _ => {
                return Err(StorageError::state(format!(
                    "{address} names more than one point; give more digits, as gos v change show --at REF prints them"
                )));
            }
        };
        let oid = bounded_rows(
            self,
            POINT_COMMIT,
            vec![Value::Text(payload.clone())],
            1,
            256,
            work,
        )
        .await?;
        let code = bounded_rows(
            self,
            CODE_MEMBERS,
            vec![Value::Text(payload.clone())],
            usize::MAX,
            256,
            work,
        )
        .await?;
        let rows = bounded_rows(
            self,
            CHECKIN_MEMBERS,
            vec![Value::Text(payload)],
            usize::MAX,
            4096,
            work,
        )
        .await?;
        let mut checkins = Vec::new();
        for row in &rows {
            checkins.push(PointCheckin {
                hash: text(row.first())?,
                compartment: text(row.get(1))?,
                name: text(row.get(2))?,
            });
        }
        Ok(PointVersion {
            address,
            oid: texts(&oid)?.into_iter().next(),
            checkins,
            code: texts(&code)?,
        })
    }

    /// Find the points that a link `point:PREFIX` may name (WKL-06 of the wikilinks
    /// amendment), withdrawn points included, so that a link never moves to another point in
    /// silence.
    /// # Arguments
    /// * `prefix` - The prefix, in lowercase hex, which `version_name::point_prefix` checked.
    /// * `work` - The operation ledger.
    /// # Returns
    /// Up to nine points, each with its payload hash, whether it is withdrawn and its change.
    /// # Errors
    /// Refuses SQL failures.
    pub(super) async fn point_candidates(
        &mut self,
        prefix: &str,
        work: &mut Budget,
    ) -> Result<Vec<(String, bool, String)>, StorageError> {
        let rows = bounded_rows(
            self,
            POINT_CANDIDATES,
            vec![Value::Text(prefix.into())],
            9,
            256,
            work,
        )
        .await?;
        rows.iter()
            .map(|row| {
                Ok((
                    text(row.first())?,
                    row.get(1) == Some(&Value::Integer(1)),
                    text(row.get(2))?,
                ))
            })
            .collect()
    }

    /// Say whether the SQLite file holds the bytes of a check-in C of a point.
    /// # Arguments
    /// * `hash` - The hash of the check-in.
    /// * `work` - The operation ledger.
    /// # Returns
    /// True when a blob of the hash holds bytes, and false when the SQLite file lacks them.
    /// # Errors
    /// Refuses SQL failures.
    pub(super) async fn holds_checkin(
        &mut self,
        hash: &str,
        work: &mut Budget,
    ) -> Result<bool, StorageError> {
        let held = bounded_rows(self, HELD, vec![Value::Text(hash.into())], 1, 64, work).await?;
        Ok(matches!(
            held.first().and_then(|row| row.first()),
            Some(Value::Integer(1..))
        ))
    }

    /// Say why a check-in C of a point is unavailable.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `hash` - The hash of the check-in.
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `ledgers` - The operation and parser ledgers.
    /// # Returns
    /// The words of each reason: the SQLite file no longer holds the check-in, or `gos v
    /// purge` removed a working file of it, by the rule of `purge_time` of `purge.rs`, with
    /// the date of the purge. None when the whole check-in is available.
    /// # Errors
    /// Refuses a check-in that does not parse, exhausted ceilings and SQL failures.
    pub(super) async fn unavailable_in(
        &mut self,
        principal: &Principal,
        hash: &str,
        limits: AdmissionLimits,
        ledgers: (&mut Budget, &mut ParseWork),
    ) -> Result<Vec<String>, StorageError> {
        let (work, parse) = ledgers;
        if !self.holds_checkin(hash, work).await? {
            return Ok(vec![format!(
                "unavailable: the SQLite file no longer holds the check-in {hash}"
            )]);
        }
        let commit = self
            .recorded_version(principal, hash, limits, work, parse)
            .await?;
        let mut words = Vec::new();
        for file in &commit.files {
            if let Some(at) = self.purge_time(file).await? {
                words.push(format!("unavailable: {}, purged on {at}", file.path));
            }
        }
        Ok(words)
    }
}

/// Find the members of one kind that a prefix matches.
/// # Arguments
/// * `tx` - The read transaction.
/// * `sql` - [`GIT_PREFIX`] or [`CHECKIN_PREFIX`].
/// * `prefix` - The prefix, in lowercase hex.
/// * `work` - The operation ledger.
/// # Returns
/// Up to eight full IDs or hashes.
/// # Errors
/// Refuses SQL failures.
async fn matching(
    tx: &mut WriteTransaction<'_>,
    sql: &str,
    prefix: &str,
    work: &mut Budget,
) -> Result<Vec<String>, StorageError> {
    let rows = bounded_rows(tx, sql, vec![Value::Text(prefix.into())], 8, 256, work).await?;
    texts(&rows)
}

/// Read the points that name REF.
/// # Arguments
/// * `tx` - The read transaction.
/// * `principal` - The authenticated owner.
/// * `at` - REF.
/// * `limits` - The ceilings of one artifact and one row.
/// * `ledgers` - The operation and parser ledgers.
/// # Returns
/// The points, or no match, or the members that a prefix matches.
/// # Errors
/// Refuses exhausted ceilings and SQL failures.
async fn read_points_at(
    tx: &mut WriteTransaction<'_>,
    principal: &Principal,
    at: AtRef<'_>,
    limits: AdmissionLimits,
    ledgers: (&mut Budget, &mut ParseWork),
) -> Result<PointsAt, StorageError> {
    let (work, parse) = ledgers;
    let (kind, member, name) = if let AtRef::Task(task) = at {
        ("state", task.to_owned(), format!("task:{task}"))
    } else {
        let gits = match at {
            AtRef::Git(prefix) | AtRef::Bare(prefix) => {
                matching(tx, GIT_PREFIX, prefix, work).await?
            }
            _ => Vec::new(),
        };
        let checkins = match at {
            AtRef::Checkin(prefix) | AtRef::Bare(prefix) => {
                matching(tx, CHECKIN_PREFIX, prefix, work).await?
            }
            _ => Vec::new(),
        };
        match (gits.as_slice(), checkins.as_slice()) {
            ([], []) => return Ok(PointsAt::NoMatch),
            ([oid], []) => ("version", oid.clone(), format!("git:{oid}")),
            ([], [hash]) => ("checkin", hash.clone(), format!("checkin:{hash}")),
            _ => {
                let mut many: Vec<String> = gits.iter().map(|oid| format!("git:{oid}")).collect();
                many.extend(checkins.iter().map(|hash| format!("checkin:{hash}")));
                return Ok(PointsAt::Many(many));
            }
        }
    };
    let rows = bounded_rows(
        tx,
        POINTS_NAMING,
        vec![Value::Text(kind.into()), Value::Text(member)],
        usize::MAX,
        256,
        work,
    )
    .await?;
    if rows.is_empty() {
        return Ok(PointsAt::NoMatch);
    }
    let all = bounded_rows(tx, ALL_POINTS, vec![], usize::MAX, 256, work).await?;
    let all = texts(&all)?;
    let mut points = Vec::new();
    let mut withdrawn = Vec::new();
    for row in &rows {
        let point = tx.point_entry(&text(row.first())?, &all, work).await?;
        // Current navigation leaves a withdrawn point out (CMP-T16).
        if point.withdrawn {
            withdrawn.push((point.address, text(row.get(1))?));
            continue;
        }
        // A check-in member, or a native version that is the code of the point, may be
        // unavailable. A version of a check-in member is read once, by its member.
        let code = bounded_rows(
            tx,
            CODE_MEMBERS,
            vec![Value::Text(point.payload.clone())],
            usize::MAX,
            256,
            work,
        )
        .await?;
        let code = texts(&code)?;
        let mut unavailable = Vec::new();
        for member in &point.members {
            let checkin = match member {
                super::PointMember::Checkin { checkin, .. } => Some(checkin),
                super::PointMember::Version { oid, .. }
                    if code.contains(oid) && !point.members.iter().any(|other| {
                        matches!(other, super::PointMember::Checkin { checkin, .. } if checkin == oid)
                    }) =>
                {
                    Some(oid)
                }
                _ => None,
            };
            if let Some(checkin) = checkin {
                for words in tx
                    .unavailable_in(principal, checkin, limits, (&mut *work, &mut *parse))
                    .await?
                {
                    unavailable.push((checkin.clone(), words));
                }
            }
        }
        points.push(PointAt {
            change: text(row.get(1))?,
            point,
            unavailable,
        });
    }
    if points.is_empty() {
        return Ok(PointsAt::Withdrawn(withdrawn));
    }
    Ok(PointsAt::Found { name, points })
}

impl LocalOwnerRepository {
    /// Read the points that name a Git commit, a check-in or a task, and change nothing.
    ///
    /// A prefix must match one Git commit or one check-in that a point names. A bare
    /// prefix that matches both kinds, or two of one kind, gives each match in its
    /// prefixed form. The call runs the checks of each command, then reads in one snapshot.
    /// # Arguments
    /// * `at` - REF, with each prefix in lowercase hex and a task by its full Gest ID.
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// The points, or no match, or the matches of a prefix.
    /// # Errors
    /// Gives the refusals of the checks of each command, a check-in of a point that does not
    /// parse, exhausted ceilings and SQL failures.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{AdmissionLimits, AtRef, LocalOwnerRepository, PointsAt,
    ///     StorageError};
    /// async fn at(owner: &mut LocalOwnerRepository, limits: AdmissionLimits)
    ///     -> Result<PointsAt, StorageError> {
    ///     owner.points_at(AtRef::Bare("09a6cb2"), limits).await
    /// }
    /// ```
    pub async fn points_at(
        &mut self,
        at: AtRef<'_>,
        limits: AdmissionLimits,
    ) -> Result<PointsAt, StorageError> {
        let (content, mut work, mut parse) = super::verification::proof_ledgers(limits)?;
        let limits = AdmissionLimits {
            content,
            parser: limits.parser,
        };
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut work)
                .await?;
            tx.check_recording_state(&self.principal, limits, &mut work)
                .await?;
            read_points_at(
                &mut tx,
                &self.principal,
                at,
                limits,
                (&mut work, &mut parse),
            )
            .await
        }
        .await;
        let result = tx.record(result);
        tx.rollback().await?;
        result
    }

    /// Read the issues and find the tasks that have a commit on a branch of the code, in one
    /// snapshot, for `gos i task list --branch NAME`, and change nothing.
    ///
    /// The call reads the issues as [`LocalOwnerRepository::list_private_issues`] does. A
    /// task has a commit on the branch when a live point names the task and names a check-in
    /// of the code whose branch is NAME (section "The issues compartment" of the compartment
    /// branches amendment). The point names the check-in as a member, or as a version of the
    /// native history when it has no check-in member of the code. A live point is neither a
    /// withdrawal nor withdrawn.
    ///
    /// A point of a done change counts. A check-in before the start of the branch is on
    /// another branch, and a Git commit is on no branch of the code. A plain NAME takes both
    /// scopes, `private:NAME` only private check-ins and `shared:NAME` only public ones. The
    /// call checks the name first, through [`check_branch_tasks_name`], then runs the checks
    /// of each command once and reads.
    /// # Arguments
    /// * `name` - The branch name, with `private:` or `shared:` before it, or none.
    /// * `limits` - The ceilings of the list call.
    /// # Returns
    /// The issues and the tasks on the branch, or the words that say that no branch of the
    /// code holds the name. An empty name and a name over 255 bytes name no branch.
    /// # Errors
    /// Refuses a prefix other than `private:` and `shared:` with status 69, and gives the
    /// refusals of the checks of each command and of the list, exhausted ceilings and SQL
    /// failures.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{BranchTasks, IssueLimits, LocalOwnerRepository, StorageError};
    /// async fn on_b(owner: &mut LocalOwnerRepository, limits: IssueLimits)
    ///     -> Result<BranchTasks, StorageError> {
    ///     owner.tasks_on_branch("B", limits).await
    /// }
    /// ```
    pub async fn tasks_on_branch(
        &mut self,
        name: &str,
        limits: IssueLimits,
    ) -> Result<BranchTasks, StorageError> {
        if let Some(words) = check_branch_tasks_name(name)? {
            return Ok(BranchTasks::NoBranch(words));
        }
        let (bare, scope) = super::branches::branch_name(name)?;
        let scope = Value::Integer(match scope {
            super::version_name::NameScope::Either => 0,
            super::version_name::NameScope::Shared => 1,
            super::version_name::NameScope::Private => 2,
        });
        // Ceilings bound each row, not the whole list, as in `list_private_issues`.
        let (_, mut work, _) = super::verification::proof_ledgers(limits.admission)?;
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut work)
                .await?;
            tx.check_recording_state(&self.principal, limits.admission, &mut work)
                .await?;
            let args = vec![Value::Text(bare.into()), scope];
            if bounded_scalar(&mut tx, CODE_BRANCH, args.clone(), &mut work).await? == 0 {
                return Ok(BranchTasks::NoBranch(format!(
                    "no branch of the code is named {name}; gos v branch list -a lists the branches"
                )));
            }
            let tickets = tx.read_typed_issues(limits, &mut work).await?;
            let rows =
                bounded_rows(&mut tx, TASKS_ON_BRANCH, args, usize::MAX, 256, &mut work).await?;
            let on = texts(&rows)?.into_iter().collect();
            Ok(BranchTasks::Tasks { tickets, on })
        }
        .await;
        let result = tx.record(result);
        tx.rollback().await?;
        result
    }
}
