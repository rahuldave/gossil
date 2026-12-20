//! Write a point by hand, and withdraw a point.
//!
//! `gos v change link` calls [`LocalOwnerRepository::link_change`]. In one write transaction
//! it checks each member that the command names and writes one private `change_point`
//! through the record store ("When Gossil writes a point" of the compartment addressing
//! amendment, COMP-13). A member is a check-in of the code or of a native compartment, a
//! version of the same change, or the exact state of a task. A change that has a live point
//! with exactly these members gets no second one.
//!
//! `gos v change unlink point:PREFIX` calls [`LocalOwnerRepository::unlink_point`]. It
//! writes the withdrawal of the point. The withdrawal is a `change_point` with the relation
//! ID, the change and the members of the point, `active: false`, and each head of the relation ID in
//! `supersedes` (CHANGE-06, decision 11). The point stays in the history. A withdrawn point
//! gets no second withdrawal.
//!
//! The rules of each record are `check_point` and `check_successor` of `change_store.rs`,
//! which the writer and the full proof share.
//!
//! ## Recommendations
//! Check each member here, before the record store, so that the refusal names what the user
//! gave. Keep the rules of the record in `change_store.rs`.
use super::change_bind::{ALL_POINTS, PointEntry};
use super::change_store::{task_ticket, text, texts, ticket_artifacts, valid_point};
use super::recorded_history::{bounded_rows, bounded_scalar};
use super::{LocalOwnerRepository, ParseWork, Principal, StorageError};
use crate::change_record::{ChangePoint, EntityId, EntityState, Member, Record, RecordRef, Scope};
use crate::native_date::NativeDate;
use crate::storage::{
    IssueLimits, PrivateRecordWrite, WriteTransaction, content::Budget, metered_query::SqlWork,
};
use libsql::Value;

/// Read the K of one change by its key.
const CHANGE_TICKET: &str =
    "SELECT ticket_uuid FROM g_change WHERE scope_key='combined' AND change_key=?1";

/// Find the check-ins whose hash starts with a prefix, with the RID of each.
const CHECKIN_PREFIX: &str = "SELECT b.uuid,b.rid FROM blob b JOIN event e ON e.objid=b.rid AND e.type='ci' WHERE substr(b.uuid,1,length(?1))=?1 ORDER BY b.rid LIMIT 2";

/// Find the native compartment of a name, in any letter case, which names one compartment.
const COMPARTMENT_NAMED: &str = "SELECT compartment_id FROM g_compartment WHERE scope_key='combined' AND backend='native' AND name=?1 COLLATE NOCASE ORDER BY compartment_id LIMIT 2";

/// Read the name of a compartment by its ID.
const COMPARTMENT_NAME: &str = "SELECT name FROM g_compartment WHERE scope_key='combined' AND compartment_id=?1 ORDER BY name LIMIT 1";

/// Find the versions of one change whose Git commit or check-in starts with a prefix, with
/// the carrier of each, among the records of the K of the change.
const VERSION_PREFIX: &str = "SELECT DISTINCT c.oid,c.payload_hash,r.carrier_hash FROM g_change_commit c JOIN g_change_record r ON r.scope_key='combined' AND r.payload_hash=c.payload_hash AND r.record_kind='change_version' AND r.target_k=?3 AND r.status='valid' WHERE c.scope_key='combined' AND c.change_key=?2 AND substr(c.oid,1,length(?1))=?1 ORDER BY 1,2,3 LIMIT 2";

/// Find the changes of other versions whose Git commit or check-in starts with a prefix,
/// with the backend of each version.
const OTHER_VERSIONS: &str = "SELECT DISTINCT change_key,backend FROM g_change_commit WHERE scope_key='combined' AND change_key<>?2 AND substr(oid,1,length(?1))=?1 ORDER BY 1,2 LIMIT 2";

/// Read the payload of each live point of one change: active, and named by no withdrawal.
pub(super) const LIVE_POINTS: &str = "SELECT DISTINCT payload_hash FROM g_change_point p WHERE scope_key='combined' AND change_key=?1 AND active=1 AND NOT EXISTS(SELECT 1 FROM g_change_supersedes s WHERE s.scope_key='combined' AND s.predecessor=p.payload_hash) ORDER BY 1";

/// Find the points, but no withdrawal, whose payload hash starts with a prefix.
const POINT_PREFIX: &str = "SELECT DISTINCT payload_hash FROM g_change_point p WHERE scope_key='combined' AND substr(payload_hash,1,length(?1))=?1 AND NOT EXISTS(SELECT 1 FROM g_change_supersedes s WHERE s.scope_key='combined' AND s.successor=p.payload_hash) ORDER BY 1 LIMIT 2";

/// Say whether a withdrawal names a point.
const WITHDRAWN: &str =
    "SELECT count(*) FROM g_change_supersedes WHERE scope_key='combined' AND predecessor=?1";

/// One check-in that `link` names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkCheckin<'a> {
    /// The name of the compartment that the user gave, `main` for the code, or `None` to
    /// take the compartment of the branch of the check-in.
    pub compartment: Option<&'a str>,
    /// The hash of the check-in or a prefix of it, of 4 to 64 lowercase hex digits.
    pub prefix: &'a str,
}

/// Ask to write a point by hand.
///
/// No field grants owner authority.
pub struct ChangeLink<'a> {
    /// The full key of the change.
    pub change: &'a str,
    /// Each check-in member.
    pub checkins: &'a [LinkCheckin<'a>],
    /// The Git commit or the check-in of each version member, in full or a prefix of 4 to 64
    /// lowercase hex digits.
    pub versions: &'a [String],
    /// The full Gest ID of each task whose exact state is a member.
    pub tasks: &'a [String],
    /// The relation ID of the new point, 32 letters from `[k-z]`.
    pub relation: &'a str,
    /// The instant of the clock, for the D card of the carrier.
    pub date: NativeDate,
    /// The login of the U card.
    pub user: &'a str,
}

/// Ask to withdraw a point.
///
/// No field grants owner authority.
pub struct PointUnlink<'a> {
    /// The prefix of the payload hash of the point, of 10 to 64 lowercase hex digits.
    pub prefix: &'a str,
    /// The instant of the clock, for the D card of the carrier.
    pub date: NativeDate,
    /// The login of the U card.
    pub user: &'a str,
}

/// What `link` or `unlink` did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PointWritten {
    /// The key of the change of the point.
    pub change: String,
    /// Whether the call wrote a record. False when `link` found a live point with the same
    /// members, or `unlink` a point that is withdrawn already.
    pub written: bool,
    /// The point.
    pub point: PointEntry,
}

impl WriteTransaction<'_> {
    /// Resolve the check-in of one member, and check that it may be a member.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `checkin` - The member as the user gave it.
    /// * `limits` - The ceilings of the call.
    /// * `ledgers` - The content and parser ledgers.
    /// # Returns
    /// The member.
    /// # Errors
    /// Refuses a prefix of no check-in or of two, a check-in whose compartment is not the
    /// one named, and a check-in that no working copy can show. Such a check-in is one
    /// whose bytes the SQLite file lacks, or a version of the code whose working file a
    /// purge removed.
    pub(super) async fn link_checkin(
        &mut self,
        principal: &Principal,
        checkin: &LinkCheckin<'_>,
        limits: IssueLimits,
        ledgers: (&mut Budget, &mut ParseWork),
    ) -> Result<Member, StorageError> {
        let (work, parse) = ledgers;
        let width = limits.admission.parser.input_bytes;
        let found = bounded_rows(
            self,
            CHECKIN_PREFIX,
            vec![Value::Text(checkin.prefix.into())],
            2,
            256,
            work,
        )
        .await?;
        let (hash, rid) = match found.as_slice() {
            [one] => (
                text(one.first())?,
                one.get(1)
                    .and_then(Value::as_integer)
                    .copied()
                    .unwrap_or_default(),
            ),
            [] => {
                return Err(StorageError::state(format!(
                    "no check-in of this repository has a hash that starts with {}; gos v timeline lists the check-ins",
                    checkin.prefix
                )));
            }
            _ => {
                return Err(StorageError::state(format!(
                    "{} names more than one check-in; give more digits",
                    checkin.prefix
                )));
            }
        };
        let branch = self.checkin_branch(rid, width, work).await?;
        let owner = match branch
            .as_deref()
            .and_then(super::compartment_branch::compartment_id)
        {
            Some(id) => id.to_owned(),
            None => principal.repository.clone(),
        };
        if let Some(name) = checkin.compartment {
            let named = bounded_rows(
                self,
                COMPARTMENT_NAMED,
                vec![Value::Text(name.into())],
                2,
                256,
                work,
            )
            .await?;
            let Some(id) = texts(&named)?.into_iter().next() else {
                return Err(StorageError::state(format!(
                    "no native compartment is named {name}; gos v compartment list lists them, and main names the code"
                )));
            };
            if id != owner {
                let held = bounded_rows(
                    self,
                    COMPARTMENT_NAME,
                    vec![Value::Text(owner.clone())],
                    1,
                    1024,
                    work,
                )
                .await?;
                let held = texts(&held)?.into_iter().next().unwrap_or(owner);
                return Err(StorageError::state(format!(
                    "the check-in {hash} is a check-in of the compartment {held}, not of {name}"
                )));
            }
        }
        // By the rule of a purged working file (`purge_time` of `purge.rs`), a C of a
        // compartment with one stays a version that a working copy may show, so a point
        // may name it, as a commit point and a bind do. A version of the code with one
        // may not (rule 5), and no check-in whose bytes the SQLite file lacks may.
        let gone = self
            .unavailable_in(principal, &hash, limits.admission, (work, parse))
            .await?;
        let shown = owner != principal.repository && self.holds_checkin(&hash, work).await?;
        if !gone.is_empty() && !shown {
            return Err(StorageError::state(format!(
                "the check-in {hash} cannot be a member of a point, because a point names only a check-in that a working copy can show: {}",
                gone.join("; ")
            )));
        }
        Ok(Member::Checkin {
            compartment: owner,
            checkin: hash,
        })
    }

    /// Resolve the version of one member, a version of the change of the point.
    /// # Arguments
    /// * `change` - The key of the change.
    /// * `k` - The K of the change.
    /// * `prefix` - The Git commit or the check-in, in full or a prefix.
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// The member.
    /// # Errors
    /// Refuses a Git commit or a check-in that no version of the change has, with the change
    /// that has it when another change has it, and a prefix of two versions.
    pub(super) async fn link_version(
        &mut self,
        change: &str,
        k: &str,
        prefix: &str,
        work: &mut Budget,
    ) -> Result<Member, StorageError> {
        let args = vec![Value::Text(prefix.into()), Value::Text(change.into())];
        let mut with_k = args.clone();
        with_k.push(Value::Text(k.into()));
        let found = bounded_rows(self, VERSION_PREFIX, with_k, 2, 256, work).await?;
        let (payload, carrier) = match found.as_slice() {
            [one] => (text(one.get(1))?, text(one.get(2))?),
            [] => {
                let others = bounded_rows(self, OTHER_VERSIONS, args, 2, 256, work).await?;
                return Err(StorageError::state(match others.first() {
                    Some(row) => {
                        let what = match text(row.get(1))?.as_str() {
                            "native" => "check-in",
                            _ => "Git commit",
                        };
                        format!(
                            "the {what} {prefix} is a version of the change {}, not of {change}; a point names only versions of its own change",
                            text(row.first())?
                        )
                    }
                    None => format!(
                        "the change {change} has no version of the Git commit or check-in {prefix}; gos v change bind binds a Git commit to a change of a Git source, and gos v commit stores a check-in of the code as a version of the current change"
                    ),
                }));
            }
            _ => {
                return Err(StorageError::state(format!(
                    "{prefix} names more than one version of the change {change}; give more digits"
                )));
            }
        };
        Ok(Member::Version(RecordRef { carrier, payload }))
    }

    /// Give the exact state of a task as a member.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `task` - The full Gest ID of the task.
    /// * `limits` - The ceilings of the call.
    /// * `ledgers` - The content and parser ledgers.
    /// # Returns
    /// The member, which names each artifact of the ticket of the task.
    /// # Errors
    /// Refuses a task that the repository lacks, and gives the refusals of its proof.
    pub(super) async fn link_state(
        &mut self,
        principal: &Principal,
        task: &str,
        limits: IssueLimits,
        ledgers: (&mut Budget, &mut ParseWork),
    ) -> Result<Member, StorageError> {
        let (work, parse) = ledgers;
        let Some(task_k) = task_ticket(self, task, work).await? else {
            return Err(StorageError::state(format!(
                "this repository holds no task {task}"
            )));
        };
        let record = self
            .prove_task(principal, &task_k, limits.admission, work, parse)
            .await?;
        let mut artifacts: Vec<String> = ticket_artifacts(self, &task_k, work)
            .await?
            .into_iter()
            .map(|(_, hash)| hash)
            .collect();
        artifacts.sort();
        Ok(Member::State {
            project: record.project_id.to_string(),
            state: EntityState {
                repository_id: principal.repository.clone(),
                key: task.to_owned(),
                ticket_uuid: task_k,
                alias_groups: artifacts.iter().map(|name| vec![name.clone()]).collect(),
                contributor_ids: artifacts,
                scope: Scope::Combined,
            },
        })
    }

    /// Resolve the prefix of the address of a point among the points, and no withdrawal.
    /// # Arguments
    /// * `prefix` - The prefix, in lowercase hex.
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// The payload hash of the point.
    /// # Errors
    /// Refuses a prefix of no point and of two.
    pub(super) async fn point_named(
        &mut self,
        prefix: &str,
        work: &mut Budget,
    ) -> Result<String, StorageError> {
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
        match texts(&found)?.as_slice() {
            [one] => Ok(one.clone()),
            [] => Err(StorageError::state(format!(
                "no point has the address {address}; gos v change show CHANGE lists the points of a change"
            ))),
            _ => Err(StorageError::state(format!(
                "{address} names more than one point; give more digits"
            ))),
        }
    }

    /// Give one point with its members and its change.
    /// # Arguments
    /// * `payload` - The payload hash of the point.
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// The point.
    /// # Errors
    /// Refuses exhausted ceilings and SQL failures.
    async fn written_point(
        &mut self,
        payload: &str,
        work: &mut Budget,
    ) -> Result<PointEntry, StorageError> {
        let all = bounded_rows(self, ALL_POINTS, vec![], usize::MAX, 256, work).await?;
        let all = texts(&all)?;
        self.point_entry(payload, &all, work).await
    }
}

impl LocalOwnerRepository {
    /// Write a point by hand in one transaction (COMP-13, COMP-T01).
    ///
    /// The call runs the checks of each command and resolves each member. A check-in is a
    /// check-in of the code or of a native compartment, which must be the one named, and the
    /// SQLite file must hold its bytes and each of its working files. A version is a version
    /// of the change. A task state names each artifact of the task. When a live point of the
    /// change has exactly these members, the call writes nothing and gives that point.
    /// Otherwise it writes one private point through the record store, runs the checks of
    /// each command again and commits.
    /// # Arguments
    /// * `request` - The change, the members, the relation ID, the date and the user.
    /// * `limits` - Finite content, parser and SQL ceilings for the whole call.
    /// # Returns
    /// What the call did, with the point.
    /// # Errors
    /// Refuses a change that the repository lacks, a request with no member and each member
    /// above that may not be one. Gives the refusals of the checks of each command and of the
    /// record store, exhausted ceilings and SQL failures.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{ChangeLink, IssueLimits, LocalOwnerRepository, PointWritten,
    ///     StorageError};
    /// async fn link(owner: &mut LocalOwnerRepository, request: ChangeLink<'_>,
    ///     limits: IssueLimits) -> Result<PointWritten, StorageError> {
    ///     owner.link_change(request, limits).await
    /// }
    /// ```
    pub async fn link_change(
        &mut self,
        request: ChangeLink<'_>,
        limits: IssueLimits,
    ) -> Result<PointWritten, StorageError> {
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
            let held = bounded_rows(
                &mut tx,
                CHANGE_TICKET,
                vec![Value::Text(request.change.into())],
                1,
                256,
                &mut budget,
            )
            .await?;
            let Some(k) = texts(&held)?.into_iter().next() else {
                return Err(StorageError::state(format!(
                    "no change has the key {}",
                    request.change
                )));
            };
            let mut members: Vec<Member> = Vec::new();
            for checkin in request.checkins {
                let member = tx
                    .link_checkin(&self.principal, checkin, limits, (&mut budget, &mut parse))
                    .await?;
                if !members.contains(&member) {
                    members.push(member);
                }
            }
            for version in request.versions {
                let member = tx
                    .link_version(request.change, &k, version, &mut budget)
                    .await?;
                if !members.contains(&member) {
                    members.push(member);
                }
            }
            for task in request.tasks {
                let member = tx
                    .link_state(&self.principal, task, limits, (&mut budget, &mut parse))
                    .await?;
                if !members.contains(&member) {
                    members.push(member);
                }
            }
            if members.is_empty() {
                return Err(StorageError::state(
                    "a point needs at least one member: --checkin, --version or --task",
                ));
            }
            let live = bounded_rows(
                &mut tx,
                LIVE_POINTS,
                vec![Value::Text(request.change.into())],
                usize::MAX,
                256,
                &mut budget,
            )
            .await?;
            for payload in texts(&live)? {
                let point = valid_point(&mut tx, &self.principal, &payload, &mut budget).await?;
                if point.members.len() == members.len()
                    && point.members.iter().all(|member| members.contains(member))
                {
                    let point = tx.written_point(&payload, &mut budget).await?;
                    return Ok(PointWritten {
                        change: request.change.to_owned(),
                        written: false,
                        point,
                    });
                }
            }
            let record = Record::ChangePoint(ChangePoint {
                change_id: EntityId {
                    key: request.change.to_owned(),
                    repository_id: self.principal.repository.clone(),
                    ticket_uuid: k,
                },
                relation_id: request.relation.to_owned(),
                members,
                active: true,
                supersedes: Vec::new(),
            });
            let references = tx
                .store_private_records(
                    &self.principal,
                    &PrivateRecordWrite {
                        entities: &[],
                        records: std::slice::from_ref(&record),
                        date: request.date,
                        user: request.user,
                        locations: &[],
                        defaults: &[],
                    },
                    limits.admission,
                    &mut budget,
                    &mut parse,
                    &mut sql,
                )
                .await?;
            tx.check_recording_state(&self.principal, limits.admission, &mut budget)
                .await?;
            let point = tx
                .written_point(&references[0].payload, &mut budget)
                .await?;
            Ok(PointWritten {
                change: request.change.to_owned(),
                written: true,
                point,
            })
        }
        .await;
        let result = tx.record(result);
        match result {
            Ok(written) if written.written => tx.commit().await.map(|()| written),
            other => {
                tx.rollback().await?;
                other
            }
        }
    }

    /// Withdraw a point in one transaction (CHANGE-06, decision 11, CMP-T16).
    ///
    /// The call runs the checks of each command and resolves the prefix among the points.
    /// When a withdrawal names the point already, it writes nothing. Otherwise it writes one
    /// private withdrawal through the record store. The withdrawal holds the change, the
    /// relation ID and the members of the point, `active: false`, and each head of the relation ID in
    /// `supersedes`. It runs the checks of each command again and commits. The point and its
    /// withdrawal stay in the history.
    /// # Arguments
    /// * `request` - The prefix of the point, the date and the user.
    /// * `limits` - Finite content, parser and SQL ceilings for the whole call.
    /// # Returns
    /// What the call did, with the point.
    /// # Errors
    /// Refuses a prefix of no point and of two. Gives the refusals of the checks of each
    /// command and of the record store, exhausted ceilings and SQL failures.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{IssueLimits, LocalOwnerRepository, PointUnlink, PointWritten,
    ///     StorageError};
    /// async fn unlink(owner: &mut LocalOwnerRepository, request: PointUnlink<'_>,
    ///     limits: IssueLimits) -> Result<PointWritten, StorageError> {
    ///     owner.unlink_point(request, limits).await
    /// }
    /// ```
    pub async fn unlink_point(
        &mut self,
        request: PointUnlink<'_>,
        limits: IssueLimits,
    ) -> Result<PointWritten, StorageError> {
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
            let payload = tx.point_named(request.prefix, &mut budget).await?;
            let point = valid_point(&mut tx, &self.principal, &payload, &mut budget).await?;
            let change = point.change_id.key.clone();
            let withdrawn = bounded_scalar(
                &mut tx,
                WITHDRAWN,
                vec![Value::Text(payload.clone())],
                &mut budget,
            )
            .await?;
            if withdrawn != 0 {
                let point = tx.written_point(&payload, &mut budget).await?;
                return Ok(PointWritten {
                    change,
                    written: false,
                    point,
                });
            }
            // A point always has its family. Without one, the withdrawal names no head, and
            // the record store refuses it.
            let heads = tx
                .point_family(&self.principal, &point.relation_id, &mut budget)
                .await?
                .map(|family| family.heads)
                .unwrap_or_default();
            let record = Record::ChangePoint(ChangePoint {
                active: false,
                supersedes: heads.into_iter().map(|(head, _)| head).collect(),
                ..point
            });
            tx.store_private_records(
                &self.principal,
                &PrivateRecordWrite {
                    entities: &[],
                    records: std::slice::from_ref(&record),
                    date: request.date,
                    user: request.user,
                    locations: &[],
                    defaults: &[],
                },
                limits.admission,
                &mut budget,
                &mut parse,
                &mut sql,
            )
            .await?;
            tx.check_recording_state(&self.principal, limits.admission, &mut budget)
                .await?;
            let point = tx.written_point(&payload, &mut budget).await?;
            Ok(PointWritten {
                change,
                written: true,
                point,
            })
        }
        .await;
        let result = tx.record(result);
        match result {
            Ok(written) if written.written => tx.commit().await.map(|()| written),
            other => {
                tx.rollback().await?;
                other
            }
        }
    }
}
