//! Bind a Git commit to a change, and read the versions and the points of a change.
//!
//! `gos v change bind --commit OID --path PATH` calls [`LocalOwnerRepository::bind_change`].
//! In one write transaction it writes the `change_version` of the commit and one
//! `change_point` through the record store (CHANGE-06, COMP-08, and the section "The point"
//! of the compartment addressing amendment). The point names the new version, the check-in
//! C of each compartment that the working copy at PATH shows, and the exact state of each
//! task that an active `planned_for` link of the change names.
//!
//! A commit that the change already holds as a version, with a point that names it, writes
//! nothing, and the call gives that point.
//!
//! `gos v commit` writes the version of a check-in of the native history and its point in
//! the transaction of the commit, through `write_commit_point` of `change_commit.rs`.
//!
//! The rules of the version and the point are `check_version` and `check_point` of
//! `change_store.rs`, which the writer and the full proof share.
//!
//! ## Recommendations
//! Read Git in the caller, before the transaction. The proof never reads Git (COMP-08).
use super::change_store::{
    carrier_refusal, next_carrier_date, task_ticket, text, texts, ticket_artifacts,
};
use super::recorded_history::{bounded_rows, bounded_scalar};
use super::{LocalOwnerRepository, ParseWork, Principal, StorageError};
use crate::change_record::{
    Backend, ChangePoint, ChangeVersion, CommitAlgorithm, CommitRef, EntityId, EntityState, Member,
    Record, RecordKind, RecordRef, Scope, Source, carrier_bytes, carrier_hash, encode_checked,
    payload_hash,
};
use crate::native_date::NativeDate;
use crate::storage::{
    IssueLimits, PrivateRecordWrite, WriteTransaction, content::Budget, metered_query::SqlWork,
};
use libsql::Value;

/// Read the K of one change by its key.
const CHANGE_TICKET: &str =
    "SELECT ticket_uuid FROM g_change WHERE scope_key='combined' AND change_key=?1";

/// Read the payload of each point of one change, in the order of its carrier. A withdrawal
/// is no point of its own. It marks the point that it names as withdrawn.
const POINTS_OF: &str = "SELECT p.payload_hash FROM g_change_point p JOIN g_change_record r ON r.scope_key='combined' AND r.payload_hash=p.payload_hash AND r.record_kind='change_point' JOIN blob b ON b.uuid=r.carrier_hash WHERE p.scope_key='combined' AND p.change_key=?1 AND NOT EXISTS(SELECT 1 FROM g_change_supersedes s WHERE s.scope_key='combined' AND s.successor=p.payload_hash) GROUP BY p.payload_hash ORDER BY min(b.rid)";

/// Say whether a withdrawal names a point.
const WITHDRAWN: &str =
    "SELECT count(*) FROM g_change_supersedes WHERE scope_key='combined' AND predecessor=?1";

/// Read the members of one point: the version first, then each check-in by the name of its
/// compartment, then each task.
const POINT_MEMBERS: &str = "SELECT p.member_kind,p.member_ref,(SELECT c.oid FROM g_change_commit c WHERE c.scope_key='combined' AND c.payload_hash=p.member_ref),(SELECT g.name FROM g_compartment g WHERE g.compartment_id=p.compartment_id),(SELECT c.backend FROM g_change_commit c WHERE c.scope_key='combined' AND c.payload_hash=p.member_ref) FROM g_change_point p WHERE p.scope_key='combined' AND p.payload_hash=?1 ORDER BY CASE p.member_kind WHEN 'version' THEN 0 WHEN 'checkin' THEN 1 ELSE 2 END,4,p.member_ref";

/// Read the commit of each version of one change, a Git commit or a check-in of the native
/// history, in the order of its carrier.
const VERSIONS_OF: &str = "SELECT c.oid FROM g_change_commit c JOIN g_change_record r ON r.scope_key='combined' AND r.payload_hash=c.payload_hash AND r.record_kind='change_version' JOIN blob b ON b.uuid=r.carrier_hash WHERE c.scope_key='combined' AND c.change_key=?1 ORDER BY b.rid";

/// Read the payload of every point, withdrawn points included, and no withdrawal.
pub(super) const ALL_POINTS: &str = "SELECT DISTINCT payload_hash FROM g_change_point p WHERE scope_key='combined' AND NOT EXISTS(SELECT 1 FROM g_change_supersedes s WHERE s.scope_key='combined' AND s.successor=p.payload_hash) ORDER BY 1";

/// Read the carrier of a stored version of one change, by its payload and its K.
const STORED_VERSION: &str = "SELECT carrier_hash FROM g_change_record WHERE scope_key='combined' AND payload_hash=?1 AND record_kind='change_version' AND target_k=?2 AND status='valid' ORDER BY carrier_hash LIMIT 1";

/// Read whether a working copy is registered with its root, device and inode.
const WORKING_COPY: &str = "SELECT count(*) FROM g_checkout c JOIN g_checkout_owner o ON o.checkout_id=c.checkout_id WHERE c.checkout_id=?1 AND c.root=?2 AND o.root_device=?3 AND o.root_inode=?4";

/// The fewest hexadecimal digits of the address of a point that a command prints.
const ADDRESS_DIGITS: usize = 10;

/// The working copy whose root holds the bound path, as its locator and its root give it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoundWorkingCopy {
    /// The checkout ID of the working copy.
    pub checkout_id: String,
    /// The canonical root of the working copy.
    pub root: String,
    /// The device of the root, as decimal text.
    pub device: String,
    /// The inode of the root, as decimal text.
    pub inode: String,
}

/// Ask to bind one Git commit to a change.
///
/// No field grants owner authority.
pub struct ChangeBind<'a> {
    /// The full key of the change.
    pub change: &'a str,
    /// The registry ID of the Git entry of the bound path.
    pub registry_id: &'a str,
    /// The algorithm of the object format of the Git repository.
    pub algorithm: CommitAlgorithm,
    /// The full ID of the commit, in lowercase hex.
    pub oid: &'a str,
    /// The full ID of each parent of the commit, in order.
    pub parents: &'a [String],
    /// The working copy whose root holds the bound path, or `None` when none does.
    pub working_copy: Option<&'a BoundWorkingCopy>,
    /// The location ID of `g_current_change` when the command took the current change of
    /// that location, or `None` when it named the change. The write then refuses when the
    /// row no longer names the change, as after a `done` that ran between the read and the
    /// write.
    pub current: Option<&'a str>,
    /// True when the command took the live change of a task, through `task:ID`. The write
    /// then refuses a change with a done mark, as after a `done` that ran between the read
    /// and the write.
    pub live: bool,
    /// The relation ID of a new point, 32 letters from `[k-z]`.
    pub relation: &'a str,
    /// The instant of the clock, for the D cards of the carriers.
    pub date: NativeDate,
    /// The login of the U cards.
    pub user: &'a str,
}

/// One member of a point, as `gos v change show` and `bind` print it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PointMember {
    /// A version: a Git commit, or a check-in of the code of the native history.
    Version {
        /// The backend of the source of the version, `git` or `native`.
        backend: String,
        /// The full ID of the Git commit, or the full hash of the check-in.
        oid: String,
    },
    /// The check-in C of a native compartment.
    Checkin {
        /// The name of the compartment.
        compartment: String,
        /// The full hash of the check-in.
        checkin: String,
    },
    /// The exact state of a task.
    State {
        /// The Gest ID of the task.
        task: String,
    },
}

/// One point of a change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PointEntry {
    /// The payload hash of the point.
    pub payload: String,
    /// The address of the point, `point:` and the shortest prefix of at least ten
    /// hexadecimal digits that no other point shares.
    pub address: String,
    /// The members: the version, then each check-in, then each task.
    pub members: Vec<PointMember>,
    /// Whether a withdrawal names the point (CHANGE-06, decision 11). A withdrawn point
    /// stays in the history, and current navigation leaves it out.
    pub withdrawn: bool,
}

/// What `bind` did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeBound {
    /// The key of the change.
    pub change: String,
    /// Whether the call wrote the version and the point. False when the change already held
    /// the commit with a point that names it.
    pub written: bool,
    /// The point that names the version.
    pub point: PointEntry,
}

/// Give the address of a point.
/// # Arguments
/// * `payload` - The payload hash of the point.
/// * `all` - The payload hash of every point.
/// # Returns
/// `point:` and the shortest prefix of at least [`ADDRESS_DIGITS`] digits that no other
/// point shares.
/// # Errors
/// Refuses a payload hash that is not lowercase hex, which only a hand edit of the SQLite
/// file leaves, since the write rule does not read the digits and `gos v verify` refuses it.
pub(super) fn address(payload: &str, all: &[String]) -> Result<String, StorageError> {
    if payload.is_empty()
        || !payload
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(StorageError::state(format!(
            "the payload hash {payload:?} of a point is not lowercase hex; gos v verify names the damage"
        )));
    }
    let mut digits = ADDRESS_DIGITS.min(payload.len());
    while digits < payload.len()
        && all
            .iter()
            .any(|other| other != payload && other.starts_with(&payload[..digits]))
    {
        digits += 1;
    }
    Ok(format!("point:{}", &payload[..digits]))
}

impl WriteTransaction<'_> {
    /// Read one point with its members.
    /// # Arguments
    /// * `payload` - The payload hash of the point.
    /// * `all` - The payload hash of every point, for the address.
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// The point.
    /// # Errors
    /// Refuses exhausted ceilings and SQL failures.
    pub(super) async fn point_entry(
        &mut self,
        payload: &str,
        all: &[String],
        work: &mut Budget,
    ) -> Result<PointEntry, StorageError> {
        let rows = bounded_rows(
            self,
            POINT_MEMBERS,
            vec![Value::Text(payload.into())],
            usize::MAX,
            1 << 16,
            work,
        )
        .await?;
        let mut members = Vec::new();
        for row in &rows {
            let reference = text(row.get(1))?;
            // Each other value is text or NULL, and the full proof replays every row.
            members.push(
                match row.first().and_then(Value::as_text).map(String::as_str) {
                    Some("version") => PointMember::Version {
                        backend: row
                            .get(4)
                            .and_then(Value::as_text)
                            .cloned()
                            .unwrap_or_default(),
                        oid: row
                            .get(2)
                            .and_then(Value::as_text)
                            .cloned()
                            .unwrap_or_default(),
                    },
                    Some("checkin") => PointMember::Checkin {
                        compartment: row
                            .get(3)
                            .and_then(Value::as_text)
                            .cloned()
                            .unwrap_or_default(),
                        checkin: reference,
                    },
                    _ => PointMember::State { task: reference },
                },
            );
        }
        let withdrawn =
            bounded_scalar(self, WITHDRAWN, vec![Value::Text(payload.into())], work).await?;
        Ok(PointEntry {
            payload: payload.to_owned(),
            address: address(payload, all)?,
            members,
            withdrawn: withdrawn != 0,
        })
    }

    /// Read the versions and the points of one change, in the order of their carriers.
    /// # Arguments
    /// * `key` - The key of the change.
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// The commit of each version, a Git commit or a check-in of the native history, and
    /// each point.
    /// # Errors
    /// Refuses exhausted ceilings and SQL failures.
    pub(super) async fn change_points(
        &mut self,
        key: &str,
        work: &mut Budget,
    ) -> Result<(Vec<String>, Vec<PointEntry>), StorageError> {
        let versions = bounded_rows(
            self,
            VERSIONS_OF,
            vec![Value::Text(key.into())],
            usize::MAX,
            256,
            work,
        )
        .await?;
        let all = bounded_rows(self, ALL_POINTS, vec![], usize::MAX, 256, work).await?;
        let all = texts(&all)?;
        let payloads = bounded_rows(
            self,
            POINTS_OF,
            vec![Value::Text(key.into())],
            usize::MAX,
            256,
            work,
        )
        .await?;
        let mut points = Vec::new();
        for payload in texts(&payloads)? {
            points.push(self.point_entry(&payload, &all, work).await?);
        }
        Ok((texts(&versions)?, points))
    }

    /// Build the members of a new point and write the version and the point.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `request` - The request.
    /// * `limits` - The ceilings of the call.
    /// * `ledgers` - The content, parser and SQL ledgers of the call.
    /// # Returns
    /// What the call did.
    /// # Errors
    /// Refuses a change that the repository lacks or whose source is not the Git entry, a
    /// working copy that is no longer registered at its root, and gives the refusals of
    /// the proofs of the tickets and of the record store.
    async fn write_bind(
        &mut self,
        principal: &Principal,
        request: &ChangeBind<'_>,
        limits: IssueLimits,
        ledgers: (&mut Budget, &mut ParseWork, &mut SqlWork),
    ) -> Result<ChangeBound, StorageError> {
        let (work, parse, sql) = ledgers;
        let admission = limits.admission;
        let host = principal.repository.clone();
        let rows = bounded_rows(
            self,
            CHANGE_TICKET,
            vec![Value::Text(request.change.into())],
            1,
            256,
            work,
        )
        .await?;
        let Some(ticket) = rows.first().map(|row| text(row.first())).transpose()? else {
            return Err(StorageError::state(format!(
                "no change has the key {}",
                request.change
            )));
        };
        let source = Source {
            backend: Backend::Git,
            repository_id: request.registry_id.to_owned(),
        };
        let stored = self.stored_change(principal, &ticket, work).await?;
        if stored.as_ref().map(|(_, held)| held) != Some(&source) {
            return Err(StorageError::state(format!(
                "the source of the change {} is not the Git entry {}",
                request.change, request.registry_id
            )));
        }
        let change_id = EntityId {
            key: request.change.to_owned(),
            repository_id: host.clone(),
            ticket_uuid: ticket.clone(),
        };
        let commit = |oid: &str| CommitRef {
            algorithm: request.algorithm,
            oid: oid.to_owned(),
            source_repository: source.clone(),
        };
        let version = Record::ChangeVersion(ChangeVersion {
            change_id: change_id.clone(),
            resolution: None,
            commit: commit(request.oid),
            actual_parents: request.parents.iter().map(|oid| commit(oid)).collect(),
            supersedes: Vec::new(),
        });
        let refuse = |why: String| {
            StorageError::state(format!("the version of the commit {}: {why}", request.oid))
        };
        let payload = encode_checked(&version).map_err(refuse)?;
        let hash = payload_hash(&payload);
        // A change that has the version keeps it, and a new point names it. Otherwise the record store gives the version the D card after
        // the newest artifact of the K (ENC-07), so the point names the carrier that the
        // store writes.
        let stored = bounded_rows(
            self,
            STORED_VERSION,
            vec![Value::Text(hash.clone()), Value::Text(ticket.clone())],
            1,
            256,
            work,
        )
        .await?;
        let carrier = match stored.first() {
            Some(row) => text(row.first())?,
            None => {
                let newest = self
                    .newest_on(principal, &ticket, admission, work, parse)
                    .await?;
                let date = next_carrier_date(request.date, newest)?;
                let carrier = carrier_bytes(
                    RecordKind::ChangeVersion,
                    &hash,
                    &ticket,
                    date,
                    request.user,
                )
                .map_err(carrier_refusal)?;
                carrier_hash(&carrier)
            }
        };
        let mut members = vec![Member::Version(RecordRef {
            carrier,
            payload: hash,
        })];
        if let Some(working) = request.working_copy {
            let registered = bounded_scalar(
                self,
                WORKING_COPY,
                vec![
                    Value::Text(working.checkout_id.clone()),
                    Value::Text(working.root.clone()),
                    Value::Text(working.device.clone()),
                    Value::Text(working.inode.clone()),
                ],
                work,
            )
            .await?;
            if registered != 1 {
                return Err(StorageError::state(format!(
                    "the working copy at {} is no longer registered as the checkout {}",
                    working.root, working.checkout_id
                )));
            }
            let shown = self
                .validate_compartment_rows(principal, &working.checkout_id, admission, work, parse)
                .await?;
            for compartment in shown {
                if let Some(commit) = compartment.shown {
                    members.push(Member::Checkin {
                        compartment: compartment.id,
                        checkin: commit.hash,
                    });
                }
            }
        }
        let linked = bounded_rows(
            self,
            super::change_store::LINKED_TO,
            vec![Value::Text(request.change.into())],
            usize::MAX,
            256,
            work,
        )
        .await?;
        for task in texts(&linked)? {
            // A link names only a task of the repository, as the proof of each write shows.
            let task_k = task_ticket(self, &task, work).await?.unwrap_or_default();
            let record = self
                .prove_task(principal, &task_k, admission, work, parse)
                .await?;
            let mut artifacts: Vec<String> = ticket_artifacts(self, &task_k, work)
                .await?
                .into_iter()
                .map(|(_, hash)| hash)
                .collect();
            artifacts.sort();
            members.push(Member::State {
                project: record.project_id.to_string(),
                state: EntityState {
                    repository_id: host.clone(),
                    key: task.clone(),
                    ticket_uuid: task_k,
                    alias_groups: artifacts.iter().map(|name| vec![name.clone()]).collect(),
                    contributor_ids: artifacts,
                    scope: Scope::Combined,
                },
            });
        }
        // A live point with exactly these members, which an earlier bind of the commit or a
        // link wrote, makes the bind write nothing.
        let live = bounded_rows(
            self,
            super::change_link::LIVE_POINTS,
            vec![Value::Text(request.change.into())],
            usize::MAX,
            256,
            work,
        )
        .await?;
        for payload in texts(&live)? {
            let held = super::change_store::valid_point(self, principal, &payload, work).await?;
            if held.members.len() == members.len()
                && held.members.iter().all(|member| members.contains(member))
            {
                let all = bounded_rows(self, ALL_POINTS, vec![], usize::MAX, 256, work).await?;
                let point = self.point_entry(&payload, &texts(&all)?, work).await?;
                return Ok(ChangeBound {
                    change: request.change.to_owned(),
                    written: false,
                    point,
                });
            }
        }
        let point = Record::ChangePoint(ChangePoint {
            change_id,
            relation_id: request.relation.to_owned(),
            members,
            active: true,
            supersedes: Vec::new(),
        });
        let references = self
            .store_private_records(
                principal,
                &PrivateRecordWrite {
                    entities: &[],
                    records: &[version, point],
                    date: request.date,
                    user: request.user,
                    locations: &[],
                    defaults: &[],
                },
                admission,
                work,
                parse,
                sql,
            )
            .await?;
        let point = &references[1].payload;
        let all = bounded_rows(self, ALL_POINTS, vec![], usize::MAX, 256, work).await?;
        let all = texts(&all)?;
        Ok(ChangeBound {
            change: request.change.to_owned(),
            written: true,
            point: self.point_entry(point, &all, work).await?,
        })
    }
}

impl LocalOwnerRepository {
    /// Bind one Git commit to a change in one transaction.
    ///
    /// The call runs the checks of each command. The change must have the Git entry as its
    /// source. When the change already holds the commit as a version and a point names that
    /// version, the call writes nothing and gives that point. Otherwise it writes the
    /// `change_version` of the commit and one point through the record store. The point
    /// names the version, the check-in C of each native compartment that the working copy
    /// shows, when a working copy is given, and the exact state of each task that an active
    /// `planned_for` link of the change names. The call then runs the checks of each command
    /// again and commits.
    /// # Arguments
    /// * `request` - The change, the commit, the working copy, the date and the user.
    /// * `limits` - Finite content, parser and SQL ceilings for the whole call.
    /// # Returns
    /// What the call did, with the point.
    /// # Errors
    /// Refuses a change that the repository lacks or whose source is another, and a working
    /// copy that is no longer registered at its root. Gives the refusals of the checks of
    /// each command and of the record store, exhausted ceilings and SQL failures.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{ChangeBind, ChangeBound, IssueLimits, LocalOwnerRepository,
    ///     StorageError};
    /// async fn bind(owner: &mut LocalOwnerRepository, request: ChangeBind<'_>,
    ///     limits: IssueLimits) -> Result<ChangeBound, StorageError> {
    ///     owner.bind_change(request, limits).await
    /// }
    /// ```
    pub async fn bind_change(
        &mut self,
        request: ChangeBind<'_>,
        limits: IssueLimits,
    ) -> Result<ChangeBound, StorageError> {
        let mut budget = Budget::new(limits.admission.content)?;
        let mut parse = ParseWork::new(limits.admission.parser)?;
        let mut sql = SqlWork {
            rows: limits.sql_rows,
            bytes: limits.sql_bytes,
        };
        let mut tx = self.store.begin_write().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            tx.check_recording_state(&self.principal, limits.admission, &mut budget)
                .await?;
            tx.require_recording_empty_tables().await?;
            if let Some(location) = request.current {
                let held = bounded_rows(
                    &mut tx,
                    super::change_start::CURRENT_CHANGE,
                    vec![
                        Value::Text(self.principal.owner.clone()),
                        Value::Text(location.into()),
                    ],
                    1,
                    256,
                    &mut budget,
                )
                .await?;
                let named = held.first().and_then(|row| row.first()).and_then(Value::as_text);
                if named.map(String::as_str) != Some(request.change) {
                    return Err(StorageError::state(format!(
                        "the change {} is no longer the current change of its location, as after a done that ran beside this bind; nothing was bound",
                        request.change
                    )));
                }
            }
            if request.live {
                let done = bounded_scalar(
                    &mut tx,
                    "SELECT count(*) FROM g_change_done WHERE scope_key='combined' AND change_key=?1",
                    vec![Value::Text(request.change.into())],
                    &mut budget,
                )
                .await?;
                if done != 0 {
                    return Err(StorageError::state(format!(
                        "the change {} is done, so its task no longer names it, as after a done that ran beside this bind; nothing was bound",
                        request.change
                    )));
                }
            }
            let bound = tx
                .write_bind(
                    &self.principal,
                    &request,
                    limits,
                    (&mut budget, &mut parse, &mut sql),
                )
                .await?;
            tx.check_recording_state(&self.principal, limits.admission, &mut budget)
                .await?;
            Ok(bound)
        }
        .await;
        let result = tx.record(result);
        tx.commit().await.and(result)
    }
}
