//! Write the native version and the point of a change in the transaction of a commit.
//!
//! `gos v commit` writes a point when the command has `--change CHANGE|task:ID`, or when
//! the working copy has a current change (open question i and the section "When Gossil
//! writes a point" of the compartment addressing amendment, COMP-T17). The commit writes
//! its check-ins first, then calls `WriteTransaction::write_commit_point` in the same
//! write transaction, so a refusal at any step writes nothing.
//!
//! The point names what the working copy shows after the commit, in each part:
//!
//! - the version of the check-in of the code that the commit wrote, a `change_version` of
//!   the native history whose commit is that check-in, and the check-in as a member of the
//!   code
//! - when the commit wrote no check-in of the code, the check-in of the code that the
//!   working copy is at, unless it is the shared root, which holds no file
//! - the check-in C of each native compartment that the working copy shows, including the C
//!   that the commit wrote or took in
//! - the exact state of each task that an active `planned_for` link of the change names
//!
//! The rules of the version and the point are `check_version` and `check_point` of
//! `change_store.rs`, which the writer and the full proof share.
//!
//! ## Recommendations
//! Keep the choice of the change in the transaction of the commit, so that a `done` or a
//! `start` that runs beside the commit cannot change it between a read and the write.
use super::change_bind::{ALL_POINTS, PointEntry};
use super::change_store::{
    carrier_refusal, next_carrier_date, task_ticket, text, texts, ticket_artifacts,
};
use super::recorded_history::{bounded_rows, bounded_scalar};
use super::{AdmissionLimits, ParseWork, Principal, StorageError};
use crate::change_record::{
    Backend, ChangePoint, ChangeVersion, CommitAlgorithm, CommitRef, EntityId, EntityState, Member,
    Record, RecordKind, RecordRef, Scope, Source, carrier_bytes, carrier_hash, encode_checked,
    payload_hash,
};
use crate::native_date::NativeDate;
use crate::storage::{
    PrivateRecordWrite, WriteTransaction, content::Budget, metered_query::SqlWork,
};
use libsql::Value;

/// The SQL result rows that the writes of one point may read.
const POINT_SQL_ROWS: u64 = 100_000;

/// The SQL result bytes that the writes of one point may read.
const POINT_SQL_BYTES: u64 = 64 << 20;

/// The refusal of a change whose source is not the native history of this repository.
const NOT_NATIVE: &str = "the change has a Git source, and a commit records the native history of this repository; gos v change bind binds its Git commits. Nothing was recorded";

/// The change that `gos v commit --change` names.
///
/// No field grants owner authority.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NamedChange<'a> {
    /// The full key of the change.
    pub key: &'a str,
    /// True when the command named the live change of a task, through `task:ID`. The write
    /// then refuses a change with a done mark, as after a `done` that ran between the read
    /// and the write.
    pub live: bool,
}

/// Ask a commit to write the version and the point of a change.
///
/// No field grants owner authority.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommitChange<'a> {
    /// The change of `--change`, or `None` for the current change of the working copy. A
    /// working copy with no current change then writes no point.
    pub named: Option<NamedChange<'a>>,
    /// The relation ID of a new point, 32 letters from `[k-z]`.
    pub relation: &'a str,
    /// The instant of the clock, for the D cards of the carriers.
    pub date: NativeDate,
}

/// The point that a commit wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommittedPoint {
    /// The key of the change.
    pub change: String,
    /// The point, with every member.
    pub point: PointEntry,
}

/// What the commit recorded, for the members of its point.
pub(super) struct CommitParts<'a> {
    /// The check-in of the code that the commit wrote, and the hash of its one parent.
    pub(super) written: Option<(&'a str, &'a str)>,
    /// The check-in of the code that the working copy is at, when the commit wrote none and
    /// it is not the shared root.
    pub(super) head: Option<&'a str>,
    /// The registry ID of each native compartment and the hash of the C that the working
    /// copy shows after the commit, in the order of the registry ID.
    pub(super) compartments: &'a [(String, String)],
    /// The actor of the commit, for the U cards of the carriers.
    pub(super) user: &'a str,
}

/// Give the algorithm of a native hash, by its length.
/// # Arguments
/// * `hash` - A full hash, of 40 digits for SHA1 or 64 for SHA3-256.
/// # Returns
/// The algorithm.
fn native_algorithm(hash: &str) -> CommitAlgorithm {
    if hash.len() == 40 {
        CommitAlgorithm::Sha1
    } else {
        CommitAlgorithm::Sha3_256
    }
}

/// Read the K of one change by its key.
const CHANGE_TICKET: &str =
    "SELECT ticket_uuid FROM g_change WHERE scope_key='combined' AND change_key=?1";

impl WriteTransaction<'_> {
    /// Choose the change of a commit.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `checkout` - The working copy.
    /// * `request` - The change of `--change`, or the current change.
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// The key and the K of the change, or `None` when the command names none and the working
    /// copy has no current change.
    /// # Errors
    /// Refuses a key of no change, a change of a task that is done, and a change whose source
    /// is not the native history of this repository.
    pub(super) async fn commit_change(
        &mut self,
        principal: &Principal,
        checkout: &str,
        request: &CommitChange<'_>,
        work: &mut Budget,
    ) -> Result<Option<(String, String)>, StorageError> {
        let key = match request.named {
            Some(named) => named.key.to_owned(),
            None => {
                let held = bounded_rows(
                    self,
                    super::change_start::CURRENT_CHANGE,
                    vec![
                        Value::Text(principal.owner.clone()),
                        Value::Text(format!("{}{checkout}", super::CHECKOUT_LOCATION)),
                    ],
                    1,
                    256,
                    work,
                )
                .await?;
                match held.first() {
                    Some(row) => text(row.first())?,
                    None => return Ok(None),
                }
            }
        };
        let rows = bounded_rows(
            self,
            CHANGE_TICKET,
            vec![Value::Text(key.clone())],
            1,
            256,
            work,
        )
        .await?;
        let Some(ticket) = rows.first().map(|row| text(row.first())).transpose()? else {
            return Err(StorageError::state(format!(
                "no change has the key {key}; nothing was recorded"
            )));
        };
        if request.named.is_some_and(|named| named.live) {
            let done = bounded_scalar(
                self,
                "SELECT count(*) FROM g_change_done WHERE scope_key='combined' AND change_key=?1",
                vec![Value::Text(key.clone())],
                work,
            )
            .await?;
            if done != 0 {
                return Err(StorageError::state(format!(
                    "the change {key} is done, so its task no longer names it, as after a done that ran beside this commit; nothing was recorded"
                )));
            }
        }
        let native = Source {
            backend: Backend::Native,
            repository_id: principal.repository.clone(),
        };
        // `gos v commit` refuses a change of a Git source by its key before this write, so
        // this refusal guards only a caller of the library.
        let stored = self.stored_change(principal, &ticket, work).await?;
        stored
            .is_some_and(|(_, held)| held == native)
            .then_some(())
            .ok_or(StorageError::state(NOT_NATIVE))?;
        Ok(Some((key, ticket)))
    }

    /// Write the native version of the check-in of the code of a commit, and its point.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `change` - The key and the K of the change, from [`Self::commit_change`].
    /// * `request` - The relation ID and the date.
    /// * `parts` - What the commit recorded and what the working copy shows.
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `ledgers` - The operation and parser ledgers.
    /// # Returns
    /// The point.
    /// # Errors
    /// Gives the refusals of the proofs of the tickets and of the record store.
    pub(super) async fn write_commit_point(
        &mut self,
        principal: &Principal,
        change: (&str, &str),
        request: &CommitChange<'_>,
        parts: &CommitParts<'_>,
        limits: AdmissionLimits,
        ledgers: (&mut Budget, &mut ParseWork),
    ) -> Result<CommittedPoint, StorageError> {
        let (work, parse) = ledgers;
        let (key, ticket) = change;
        let host = principal.repository.clone();
        let source = Source {
            backend: Backend::Native,
            repository_id: host.clone(),
        };
        let change_id = EntityId {
            key: key.to_owned(),
            repository_id: host.clone(),
            ticket_uuid: ticket.to_owned(),
        };
        let commit = |hash: &str| CommitRef {
            algorithm: native_algorithm(hash),
            oid: hash.to_owned(),
            source_repository: source.clone(),
        };
        let mut records = Vec::new();
        let mut members = Vec::new();
        if let Some((hash, parent)) = parts.written {
            let version = Record::ChangeVersion(ChangeVersion {
                change_id: change_id.clone(),
                resolution: None,
                commit: commit(hash),
                actual_parents: vec![commit(parent)],
                supersedes: Vec::new(),
            });
            let payload = encode_checked(&version).map_err(StorageError::state)?;
            let payload = payload_hash(&payload);
            // The record store gives the version the D card after the newest artifact of the
            // K (ENC-07), so the point names the carrier that the store writes.
            let newest = self
                .newest_on(principal, ticket, limits, work, parse)
                .await?;
            let date = next_carrier_date(request.date, newest)?;
            let carrier = carrier_bytes(
                RecordKind::ChangeVersion,
                &payload,
                ticket,
                date,
                parts.user,
            )
            .map_err(carrier_refusal)?;
            members.push(Member::Version(RecordRef {
                carrier: carrier_hash(&carrier),
                payload,
            }));
            records.push(version);
        }
        if let Some(code) = parts.written.map(|(hash, _)| hash).or(parts.head) {
            members.push(Member::Checkin {
                compartment: host.clone(),
                checkin: code.to_owned(),
            });
        }
        for (id, hash) in parts.compartments {
            members.push(Member::Checkin {
                compartment: id.clone(),
                checkin: hash.clone(),
            });
        }
        let linked = bounded_rows(
            self,
            super::change_store::LINKED_TO,
            vec![Value::Text(key.into())],
            usize::MAX,
            256,
            work,
        )
        .await?;
        for task in texts(&linked)? {
            // A link names only a task of the repository, as the proof of each write shows.
            let task_k = task_ticket(self, &task, work).await?.unwrap_or_default();
            let record = self
                .prove_task(principal, &task_k, limits, work, parse)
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
        // Each commit that writes a point wrote a check-in of the code or a C, so the point
        // has a member; the encoder refuses a point with none.
        records.push(Record::ChangePoint(ChangePoint {
            change_id,
            relation_id: request.relation.to_owned(),
            members,
            active: true,
            supersedes: Vec::new(),
        }));
        let mut sql = SqlWork {
            rows: POINT_SQL_ROWS,
            bytes: POINT_SQL_BYTES,
        };
        let references = self
            .store_private_records(
                principal,
                &PrivateRecordWrite {
                    entities: &[],
                    records: &records,
                    date: request.date,
                    user: parts.user,
                    locations: &[],
                    defaults: &[],
                },
                limits,
                work,
                parse,
                &mut sql,
            )
            .await?;
        // The point is the last record of the write.
        let point = references
            .last()
            .map(|reference| reference.payload.clone())
            .unwrap_or_default();
        let all = bounded_rows(self, ALL_POINTS, vec![], usize::MAX, 256, work).await?;
        let all = texts(&all)?;
        Ok(CommittedPoint {
            change: key.to_owned(),
            point: self.point_entry(&point, &all, work).await?,
        })
    }
}

#[cfg(test)]
#[path = "../../tests/support/storage_change_commit.rs"]
mod tests;
