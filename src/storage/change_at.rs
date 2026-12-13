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
//! `update`, `checkout`, `cat` and `diff` resolve `point:PREFIX` through
//! `WriteTransaction::point_version`, which gives the Git commit of the version of the point
//! and the check-in C of each compartment that it names.
//!
//! A check-in C of a point whose bytes the SQLite file lacks, and a working file of a C that
//! `gos v purge` removed, read as unavailable.
//!
//! ## Recommendations
//! Keep each lookup on the derived rows of `g_change_point` and `g_change_commit`, which the
//! full proof compares with the records.
use super::change_bind::{ALL_POINTS, PointEntry};
use super::change_store::{text, texts};
use super::recorded_history::bounded_rows;
use super::{AdmissionLimits, LocalOwnerRepository, ParseWork, StorageError};
use crate::storage::{WriteTransaction, content::Budget, policy::Principal};
use libsql::Value;

/// Find the Git commits that a point names whose ID starts with a prefix.
const GIT_PREFIX: &str = "SELECT DISTINCT c.oid FROM g_change_commit c JOIN g_change_point p ON p.scope_key='combined' AND p.member_kind='version' AND p.member_ref=c.payload_hash WHERE c.scope_key='combined' AND c.backend='git' AND substr(c.oid,1,length(?1))=?1 ORDER BY 1 LIMIT 8";

/// Find the check-ins that a point names whose hash starts with a prefix.
const CHECKIN_PREFIX: &str = "SELECT DISTINCT member_ref FROM g_change_point WHERE scope_key='combined' AND member_kind='checkin' AND substr(member_ref,1,length(?1))=?1 ORDER BY 1 LIMIT 8";

/// Find each point that names a member, with its change, in the order of its carrier. A
/// version member names the payload of the version, so a Git commit finds its versions
/// first.
const POINTS_NAMING: &str = "SELECT p.payload_hash,p.change_key FROM g_change_point p JOIN g_change_record r ON r.scope_key='combined' AND r.payload_hash=p.payload_hash AND r.record_kind='change_point' JOIN blob b ON b.uuid=r.carrier_hash WHERE p.scope_key='combined' AND NOT EXISTS(SELECT 1 FROM g_change_supersedes s WHERE s.scope_key='combined' AND s.successor=p.payload_hash) AND p.member_kind=?1 AND ((?1='version' AND p.member_ref IN (SELECT c.payload_hash FROM g_change_commit c WHERE c.scope_key='combined' AND c.backend='git' AND c.oid=?2)) OR (?1<>'version' AND p.member_ref=?2)) GROUP BY p.payload_hash ORDER BY min(b.rid)";

/// Find the points, but no withdrawal, whose payload hash starts with a prefix, and say for
/// each whether a withdrawal names it.
const POINT_PREFIX: &str = "SELECT DISTINCT payload_hash,EXISTS(SELECT 1 FROM g_change_supersedes w WHERE w.scope_key='combined' AND w.predecessor=p.payload_hash) FROM g_change_point p WHERE scope_key='combined' AND substr(payload_hash,1,length(?1))=?1 AND NOT EXISTS(SELECT 1 FROM g_change_supersedes s WHERE s.scope_key='combined' AND s.successor=p.payload_hash) ORDER BY 1 LIMIT 2";

/// Read the check-in members of one point that are check-ins C of a native compartment,
/// with the name of each compartment, by name. The row `main` of `g_compartment`, which
/// has no declaration, names the code.
const CHECKIN_MEMBERS: &str = "SELECT p.member_ref,coalesce(p.compartment_id,''),coalesce((SELECT g.name FROM g_compartment g WHERE g.compartment_id=p.compartment_id ORDER BY g.scope_key LIMIT 1),p.compartment_id,'') FROM g_change_point p WHERE p.scope_key='combined' AND p.payload_hash=?1 AND p.member_kind='checkin' AND EXISTS(SELECT 1 FROM g_compartment g WHERE g.compartment_id=p.compartment_id AND g.declaration_payload IS NOT NULL) ORDER BY 3,1";

/// Read the check-in members of one point that are check-ins of the code.
const CODE_MEMBERS: &str = "SELECT p.member_ref FROM g_change_point p WHERE p.scope_key='combined' AND p.payload_hash=?1 AND p.member_kind='checkin' AND NOT EXISTS(SELECT 1 FROM g_compartment g WHERE g.compartment_id=p.compartment_id AND g.declaration_payload IS NOT NULL) ORDER BY 1";

/// Read the Git commit of the version of one point.
const POINT_COMMIT: &str = "SELECT c.oid FROM g_change_point p JOIN g_change_commit c ON c.scope_key='combined' AND c.backend='git' AND c.payload_hash=p.member_ref WHERE p.scope_key='combined' AND p.payload_hash=?1 AND p.member_kind='version' ORDER BY 1 LIMIT 1";

/// Say whether the SQLite file holds the bytes of an artifact.
const HELD: &str = "SELECT count(*) FROM blob WHERE uuid=?1 AND size>=0";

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
    /// Each check-in member that is unavailable, with the words that say why: the SQLite
    /// file no longer holds it, or `gos v purge` removed a working file of it.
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
    /// The hash of each check-in of the code that the point names. A version name
    /// `point:PREFIX` reads the code of a point that names exactly one, such as a point of
    /// `gos v commit --change`.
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
    /// The words that name the Git commit of the version.
    pub(super) fn code_words(&self) -> String {
        let mut words = self.oid.as_ref().map_or_else(
            || "the point names no version of the code".to_owned(),
            |oid| format!("its code is the Git commit {oid}, which Git holds"),
        );
        for hash in &self.code {
            words.push_str(&format!(
                "; it names the check-in {hash} of the code, which -r {hash} reads"
            ));
        }
        words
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
    /// purge` removed a working file of it. None when the whole check-in is available.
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
        for file in commit.files.iter().filter(|file| file.rid == 0) {
            let at = self
                .purged_on(&file.hash)
                .await?
                .map_or_else(String::new, |(_, at)| format!(", purged on {at}"));
            words.push(format!("unavailable: {}{at}", file.path));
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
        let mut unavailable = Vec::new();
        for member in &point.members {
            if let super::PointMember::Checkin { checkin, .. } = member {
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
}
