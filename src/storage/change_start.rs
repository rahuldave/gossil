//! Start the implicit change of a task, and read the changes of a repository.
//!
//! `gos v change start task:ID --path PATH` calls [`LocalOwnerRepository::start_change`].
//! In one write transaction it finds the live changes of the task for the source of the
//! command. A change is live for a task when it has an active `planned_for` link to the
//! task and no done mark ("The issue as the forward name" of the compartment addressing
//! amendment).
//!
//! With none, it writes the implicit change. The change is a private Gest artifact entity,
//! with its `logical_change` declaration and its `planned_for` link (CHANGE-01, CHANGE-02,
//! decisions 1 and 2). With one, it takes that change. In both cases it makes the change
//! the current change of the location of the command (COMP-07, SRC-11). With two or more,
//! it writes nothing and gives their keys.
//!
//! The location of a Git source is its row of `g_source_location`. The location of the
//! native history is the working copy of the command, and `g_current_change` names it as
//! `checkout:` and the checkout ID. `gos v close` removes that row with the checkout.
//!
//! [`LocalOwnerRepository::find_changes`] reads the changes for `gos v change show`. The
//! full proof checks each row of `g_current_change` in
//! `WriteTransaction::admit_current_changes`.
//!
//! ## Recommendations
//! Keep the rules of a record in `change_store.rs`, which the writer and the proof share.
use super::change_store::{carrier_refusal, task_ticket, text, texts, ticket_artifacts};
use super::recorded_history::{bounded_rows, bounded_scalar, native_name};
use super::{AdmissionLimits, LocalOwnerRepository, ParseWork, Principal, StorageError};
use crate::change_record::{
    Backend, EntityId, EntityState, LogicalChange, PlannedForLink, Record, RecordKind, RecordRef,
    Scope, Source, carrier_bytes, carrier_hash, encode_checked, payload_hash,
};
use crate::native_date::NativeDate;
use crate::storage::{
    IssueLimits, IssueRecord, PrivateRecordWrite, WriteTransaction, content::Budget,
    metered_query::SqlWork,
};
use libsql::Value;
use std::collections::BTreeMap;

/// The fixed-cost rule of `g_current_change`, which open and each write run. It is true
/// when a row names another owner, no change, a done change or no location. `verify` runs
/// it too. `done` clears each current row of its change, so a row of a done change is
/// never written, and a later bind does not take the done change in silence.
pub(super) const CURRENT_CHANGE_RULE: &str = "SELECT EXISTS(SELECT 1 FROM g_current_change x WHERE NOT EXISTS(SELECT 1 FROM g_local_owner o WHERE o.owner_id=x.owner_id) OR NOT EXISTS(SELECT 1 FROM g_change c WHERE c.scope_key='combined' AND c.change_key=x.change_key AND c.ticket_uuid=x.change_ticket) OR EXISTS(SELECT 1 FROM g_change_done d WHERE d.scope_key='combined' AND d.change_key=x.change_key) OR NOT (EXISTS(SELECT 1 FROM g_source_location l WHERE l.owner_id=x.owner_id AND l.location_id=x.location_id) OR EXISTS(SELECT 1 FROM g_checkout k WHERE 'checkout:'||k.checkout_id=x.location_id)))";

/// The start of the location of a working copy in `g_current_change`. The checkout ID
/// follows it. A location ID of a Git worktree is 32 letters from `[k-z]`, so the two
/// never meet.
pub const CHECKOUT_LOCATION: &str = "checkout:";

/// Read the keys of the live changes of one task. A live change has an active `planned_for`
/// link to the task that no link replaces, and has no done mark.
const LIVE_CHANGES: &str = "SELECT DISTINCT i.change_key FROM g_change_issue i WHERE i.scope_key='combined' AND i.role='planned_for' AND i.active=1 AND i.issue_key=?1 AND NOT EXISTS(SELECT 1 FROM g_change_supersedes s WHERE s.scope_key='combined' AND s.predecessor=i.payload_hash) AND NOT EXISTS(SELECT 1 FROM g_change_done d WHERE d.scope_key='combined' AND d.change_key=i.change_key) ORDER BY 1";

/// Read the K and the declaration heads of one change.
const CHANGE_ROW: &str = "SELECT ticket_uuid,declaration_heads FROM g_change WHERE scope_key='combined' AND change_key=?1";

/// Read the key of each change whose key starts with a prefix.
const CHANGES_MATCHING: &str =
    "SELECT change_key FROM g_change WHERE scope_key='combined' AND change_key GLOB ?1 ORDER BY 1";

/// Read the task of each active `planned_for` link of one change.
const LINKED_TASKS: &str = "SELECT DISTINCT issue_key FROM g_change_issue WHERE scope_key='combined' AND role='planned_for' AND active=1 AND change_key=?1 ORDER BY 1";

/// Read the key of the current change of one location of the owner.
pub(super) const CURRENT_CHANGE: &str =
    "SELECT change_key FROM g_current_change WHERE owner_id=?1 AND location_id=?2";

/// Read the title and the body of the entity of one change.
const DESCRIPTION: &str =
    "SELECT title,body FROM g_gest_artifacts WHERE scope_key='combined' AND id=?1";

/// Read the versions JSON of the done mark of one change, and the commit of each finished
/// version. A commit is a Git commit or a check-in of the native history, in the order of the
/// carriers, as in the versions of `show`.
const DONE_OF: &str = "SELECT d.versions,(SELECT group_concat(oid,' ') FROM (SELECT c.oid FROM g_change_commit c JOIN g_change_record r ON r.scope_key='combined' AND r.payload_hash=c.payload_hash AND r.record_kind='change_version' JOIN blob b ON b.uuid=r.carrier_hash WHERE c.scope_key='combined' AND c.change_key=d.change_key AND EXISTS(SELECT 1 FROM json_each(d.versions) v WHERE v.value=c.payload_hash) ORDER BY b.rid)) FROM g_change_done d WHERE d.scope_key='combined' AND d.change_key=?1 ORDER BY d.payload_hash LIMIT 1";

/// Read the label of a registry entry.
const LABEL: &str =
    "SELECT name FROM g_compartment WHERE compartment_id=?1 AND declaration_payload IS NOT NULL";

/// The source of `gos v change start`, with the location that holds its current change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangeSource {
    /// A registered Git repository, at one of its locations (SRC-09).
    Git {
        /// The registry ID of the entry.
        registry_id: String,
        /// The ID of the row of `g_source_location`.
        location_id: String,
    },
    /// The native history of the host, in one working copy.
    Native {
        /// The ID of the checkout of the working copy.
        checkout_id: String,
    },
}

/// Ask to start the change of a task.
///
/// No field grants owner authority.
pub struct ChangeStart<'a> {
    /// The full Gest ID of the task.
    pub task: &'a str,
    /// The source of the command and its location.
    pub source: &'a ChangeSource,
    /// The Gest ID of a new change, used only when the task has no live change.
    pub key: &'a str,
    /// The K of a new change, 40 lowercase hex characters.
    pub ticket: &'a str,
    /// The relation ID of a new `planned_for` link, 32 letters from `[k-z]`.
    pub relation: &'a str,
    /// The instant of the clock, for the D card of a new change.
    pub date: NativeDate,
    /// The same instant as the JSON RFC3339 string of the Gest timestamps.
    pub stamp: &'a serde_json::Value,
    /// The login of the U cards.
    pub user: &'a str,
}

/// The values of a new change, which [`WriteTransaction::write_change_entity`] writes.
pub(super) struct NewChange<'a> {
    /// The Gest ID of the change.
    pub(super) key: &'a str,
    /// The K of the change, 40 lowercase hex characters.
    pub(super) ticket: &'a str,
    /// The Gest ID of the project of the change.
    pub(super) project: &'a str,
    /// The title of the entity.
    pub(super) title: &'a str,
    /// The body of the entity, its description.
    pub(super) body: &'a str,
    /// The source of the change.
    pub(super) source: &'a ChangeSource,
    /// The instant of the D card of the creation.
    pub(super) date: NativeDate,
    /// The same instant as the JSON RFC3339 string of the Gest timestamps.
    pub(super) stamp: &'a serde_json::Value,
    /// The login of the U cards.
    pub(super) user: &'a str,
}

/// What `start` did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangeStarted {
    /// It wrote a new change, which is now current. The value is its key.
    Made(String),
    /// It took the one live change, which is now current. The value is its key.
    Current(String),
    /// The task has two or more live changes for the source, so it wrote nothing. The
    /// value holds their keys.
    Several(Vec<String>),
}

/// One change, as `gos v change show` prints it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeEntry {
    /// The key of the change, the Gest ID of its artifact entity.
    pub key: String,
    /// The K of the entity.
    pub ticket: String,
    /// The backend of the source, `git` or `native`.
    pub backend: String,
    /// The registry ID of a Git source, or the repository ID of the host.
    pub repository_id: String,
    /// The label of a Git source, or `None` for the native history.
    pub label: Option<String>,
    /// The title of the entity of the change.
    pub title: String,
    /// The body of the entity of the change, its description (COMP-11).
    pub body: String,
    /// The Gest ID of each task that an active `planned_for` link names.
    pub tasks: Vec<String>,
    /// The full ID of the commit of each finished version of the done mark, a Git commit or a
    /// check-in of the native history, in ID order, or `None` when the change has no done mark.
    pub done: Option<Vec<String>>,
    /// The full ID of the commit of each version, a Git commit or a check-in of the native
    /// history, in the order of its carrier. The backend of the source tells them apart.
    pub versions: Vec<String>,
    /// Each point, in the order of its carrier.
    pub points: Vec<super::PointEntry>,
}

/// Which changes [`LocalOwnerRepository::find_changes`] gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangeQuery<'a> {
    /// The changes whose key starts with a prefix of letters from `[k-z]`.
    Key(&'a str),
    /// The live changes of a task, by its full Gest ID, for one source.
    Task {
        /// The full Gest ID of the task.
        task: &'a str,
        /// The source of the command.
        source: &'a ChangeSource,
    },
    /// The current change of the location of a source, when it has one.
    Current(&'a ChangeSource),
}

impl WriteTransaction<'_> {
    /// Give the source of each change of `ChangeSource` as a record value.
    /// # Arguments
    /// * `source` - The source of the command.
    /// * `host` - The repository ID of the host.
    /// # Returns
    /// The value that a declaration of that source holds.
    fn source_value(source: &ChangeSource, host: &str) -> Source {
        match source {
            ChangeSource::Git { registry_id, .. } => Source {
                backend: Backend::Git,
                repository_id: registry_id.clone(),
            },
            ChangeSource::Native { .. } => Source {
                backend: Backend::Native,
                repository_id: host.to_owned(),
            },
        }
    }

    /// Read one change with its source and its tasks.
    ///
    /// The source comes from the payload of its one declaration, which the row of
    /// `g_change` names, and which must be a valid `logical_change` of that change.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `key` - The key of the change.
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// The change.
    /// # Errors
    /// Refuses a missing change, a declaration that is not one of this build, exhausted
    /// ceilings and SQL failures.
    pub(super) async fn change_entry(
        &mut self,
        principal: &Principal,
        key: &str,
        work: &mut Budget,
    ) -> Result<ChangeEntry, StorageError> {
        let rows = bounded_rows(
            self,
            CHANGE_ROW,
            vec![Value::Text(key.into())],
            1,
            1024,
            work,
        )
        .await?;
        let row = rows
            .first()
            .ok_or_else(|| StorageError::state(format!("no change has the key {key}")))?;
        let ticket = text(row.first())?;
        let heads: Vec<String> = serde_json::from_str(&text(row.get(1))?)
            .map_err(|error| StorageError::caused("declaration heads of a change", error))?;
        let [payload] = heads.as_slice() else {
            return Err(StorageError::state(format!(
                "the change {key} has {} declarations, and this build reads one",
                heads.len()
            )));
        };
        let (_, _, bytes) = self.recorded_content(principal, payload, work).await?;
        let crate::change_record::ReadOutcome::Valid(record) = crate::change_record::read(&bytes)
        else {
            return Err(StorageError::state(format!(
                "the declaration {payload} of the change {key} is not a valid record"
            )));
        };
        let source = match *record {
            Record::LogicalChange(change) if change.change_id.key == key => {
                change.source_repository
            }
            _ => None,
        };
        let Some(source) = source else {
            return Err(StorageError::state(format!(
                "the declaration {payload} of the change {key} is no logical change of it with a source"
            )));
        };
        let (backend, label) = match source.backend {
            Backend::Git => {
                let label = bounded_rows(
                    self,
                    LABEL,
                    vec![Value::Text(source.repository_id.clone())],
                    1,
                    1 << 16,
                    work,
                )
                .await?;
                (
                    "git",
                    label
                        .first()
                        .and_then(|row| row.first())
                        .and_then(Value::as_text)
                        .cloned(),
                )
            }
            Backend::Native => ("native", None),
        };
        let linked = bounded_rows(
            self,
            LINKED_TASKS,
            vec![Value::Text(key.into())],
            usize::MAX,
            256,
            work,
        )
        .await?;
        let tasks = texts(&linked)?;
        let (versions, points) = self.change_points(key, work).await?;
        let described = bounded_rows(
            self,
            DESCRIPTION,
            vec![Value::Text(key.into())],
            1,
            usize::MAX,
            work,
        )
        .await?;
        // The full proof replays the typed row of each entity, so each value is text.
        let field = |at: usize| {
            described
                .first()
                .and_then(|row| row.get(at))
                .and_then(Value::as_text)
                .cloned()
                .unwrap_or_default()
        };
        let (title, body) = (field(0), field(1));
        let done = bounded_rows(
            self,
            DONE_OF,
            vec![Value::Text(key.into())],
            1,
            1 << 20,
            work,
        )
        .await?;
        let done = done.first().map(|row| {
            row.get(1)
                .and_then(Value::as_text)
                .map(|oids| oids.split(' ').map(str::to_owned).collect())
                .unwrap_or_default()
        });
        Ok(ChangeEntry {
            key: key.to_owned(),
            ticket,
            backend: backend.to_owned(),
            repository_id: source.repository_id,
            label,
            title,
            body,
            tasks,
            done,
            versions,
            points,
        })
    }

    /// Give the live changes of one task for one source, in key order.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `task` - The full Gest ID of the task.
    /// * `source` - The source of the command.
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// The changes.
    /// # Errors
    /// Gives the refusals of [`Self::change_entry`].
    async fn live_changes(
        &mut self,
        principal: &Principal,
        task: &str,
        source: &ChangeSource,
        work: &mut Budget,
    ) -> Result<Vec<ChangeEntry>, StorageError> {
        let host = principal.repository.clone();
        let wanted = Self::source_value(source, &host);
        let keys = bounded_rows(
            self,
            LIVE_CHANGES,
            vec![Value::Text(task.into())],
            usize::MAX,
            256,
            work,
        )
        .await?;
        let mut found = Vec::new();
        for row in &keys {
            let entry = self
                .change_entry(principal, &text(row.first())?, work)
                .await?;
            let backend = wanted.backend.as_str();
            if entry.backend == backend && entry.repository_id == wanted.repository_id {
                found.push(entry);
            }
        }
        Ok(found)
    }

    /// Give the location of the current change of a source, after a check that it is
    /// still registered.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `source` - The source of the command.
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// The location ID of `g_current_change`.
    /// # Errors
    /// Refuses a location or a checkout that the repository no longer registers,
    /// exhausted ceilings and SQL failures.
    pub(super) async fn location_of(
        &mut self,
        principal: &Principal,
        source: &ChangeSource,
        work: &mut Budget,
    ) -> Result<String, StorageError> {
        match source {
            ChangeSource::Git {
                registry_id,
                location_id,
            } => {
                let held = bounded_scalar(self, "SELECT count(*) FROM g_source_location WHERE owner_id=?1 AND location_id=?2 AND registry_id=?3", vec![Value::Text(principal.owner.clone()), Value::Text(location_id.clone()), Value::Text(registry_id.clone())], work).await?;
                if held != 1 {
                    return Err(StorageError::state(format!(
                        "the location {location_id} of the registry entry {registry_id} is no longer registered"
                    )));
                }
                Ok(location_id.clone())
            }
            ChangeSource::Native { checkout_id } => {
                let held = bounded_scalar(
                    self,
                    "SELECT count(*) FROM g_checkout WHERE checkout_id=?1",
                    vec![Value::Text(checkout_id.clone())],
                    work,
                )
                .await?;
                if held != 1 {
                    return Err(StorageError::state(format!(
                        "the checkout {checkout_id} is no longer registered"
                    )));
                }
                Ok(format!("{CHECKOUT_LOCATION}{checkout_id}"))
            }
        }
    }

    /// Refuse a row of `g_current_change` that does not name a change of its location.
    ///
    /// Each row belongs to the owner and names a change of the repository by its key and
    /// its K. A location of a Git worktree is a row of `g_source_location` of the owner,
    /// and the source of the change is its registry entry. A location `checkout:ID` is a
    /// registered checkout, and the source of the change is the native history of the
    /// host. The full proof calls it.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `changes` - The K and the source of each change, by its key.
    /// * `row_bytes` - The ceiling of one row.
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// Success when every row holds.
    /// # Errors
    /// Refuses the first row that breaks a rule, by its location, exhausted ceilings and
    /// SQL failures.
    pub(super) async fn admit_current_changes(
        &mut self,
        principal: &Principal,
        changes: &BTreeMap<String, (String, Source)>,
        row_bytes: usize,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        let count =
            bounded_scalar(self, "SELECT count(*) FROM g_current_change", vec![], work).await?;
        let rows = bounded_rows(
            self,
            "SELECT owner_id,location_id,change_key,change_ticket FROM g_current_change ORDER BY owner_id,location_id",
            vec![],
            usize::try_from(count).unwrap_or(0).saturating_add(1),
            row_bytes,
            work,
        )
        .await?;
        for row in &rows {
            let location = text(row.get(1))?;
            let refuse = |why: &str| {
                StorageError::state(format!(
                    "the current change of the location {location} {why}"
                ))
            };
            if text(row.first())? != principal.owner {
                return Err(refuse("belongs to another owner"));
            }
            let key = text(row.get(2))?;
            let held_ticket = text(row.get(3))?;
            let Some((_, source)) = changes
                .get(&key)
                .filter(|(ticket, _)| *ticket == held_ticket)
            else {
                return Err(refuse("names no change of this repository"));
            };
            let fits = if let Some(checkout) = location.strip_prefix(CHECKOUT_LOCATION) {
                let held = bounded_scalar(
                    self,
                    "SELECT count(*) FROM g_checkout WHERE checkout_id=?1",
                    vec![Value::Text(checkout.into())],
                    work,
                )
                .await?;
                held == 1
                    && source.backend == Backend::Native
                    && source.repository_id == principal.repository
            } else {
                let registry = bounded_rows(self, "SELECT registry_id FROM g_source_location WHERE owner_id=?1 AND location_id=?2", vec![Value::Text(principal.owner.clone()), Value::Text(location.clone())], 1, 256, work).await?;
                source.backend == Backend::Git
                    && registry
                        .first()
                        .and_then(|row| row.first())
                        .and_then(Value::as_text)
                        == Some(&source.repository_id)
            };
            if !fits {
                return Err(refuse(&format!(
                    "names the change {key}, whose source is not the source of that location"
                )));
            }
        }
        Ok(())
    }

    /// Prove the ticket of a task, and give its values.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `ticket` - The K of the task.
    /// * `admission` - The admission ceilings.
    /// * `work` - The operation's content ledger.
    /// * `parse` - The operation's parser ledger.
    /// # Returns
    /// The values of the task.
    /// # Errors
    /// Refuses a ticket that its proof refuses or that is no task.
    pub(super) async fn prove_task(
        &mut self,
        principal: &Principal,
        ticket: &str,
        admission: AdmissionLimits,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<crate::gest_task_values::TaskValues, StorageError> {
        let (_, issue) = self
            .prove_ticket(principal, ticket, admission, work, parse)
            .await?;
        match issue.record {
            IssueRecord::Task(task) => Ok(task),
            _ => Err(StorageError::state(format!(
                "the ticket {ticket} is no task"
            ))),
        }
    }

    /// Write the implicit change of a task, with its entity, its declaration and its link.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `request` - The request.
    /// * `task_ticket` - The K of the task.
    /// * `limits` - The ceilings of the call.
    /// * `ledgers` - The content, parser and SQL ledgers of the call.
    /// # Returns
    /// Success after the write.
    /// # Errors
    /// Refuses a task that its proof refuses, and gives the refusals of
    /// [`Self::write_change_entity`].
    async fn write_change(
        &mut self,
        principal: &Principal,
        request: &ChangeStart<'_>,
        task_ticket: &str,
        limits: IssueLimits,
        ledgers: (&mut Budget, &mut ParseWork, &mut SqlWork),
    ) -> Result<(), StorageError> {
        let task = self
            .prove_task(
                principal,
                task_ticket,
                limits.admission,
                ledgers.0,
                ledgers.1,
            )
            .await?;
        let entity = NewChange {
            key: request.key,
            ticket: request.ticket,
            project: &task.project_id.to_string(),
            title: &task.title,
            body: "",
            source: request.source,
            date: request.date,
            stamp: request.stamp,
            user: request.user,
        };
        let link = (request.task, task_ticket, request.relation);
        self.write_change_entity(principal, &entity, Some(link), limits, ledgers)
            .await
    }

    /// Write a new change, with its entity and its declaration, and its `planned_for` link
    /// when a task is given.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `request` - The values of the change.
    /// * `link` - The full Gest ID of the task, its K and the relation ID of the link, or
    ///   `None` for a change with no task (COMP-T09).
    /// * `limits` - The ceilings of the call.
    /// * `ledgers` - The content, parser and SQL ledgers of the call.
    /// # Returns
    /// Success after the write.
    /// # Errors
    /// Refuses a value that an encoder refuses, and gives the refusals of the record store.
    pub(super) async fn write_change_entity(
        &mut self,
        principal: &Principal,
        request: &NewChange<'_>,
        link: Option<(&str, &str, &str)>,
        limits: IssueLimits,
        ledgers: (&mut Budget, &mut ParseWork, &mut SqlWork),
    ) -> Result<(), StorageError> {
        let (work, parse, sql) = ledgers;
        let host = principal.repository.clone();
        let refuse =
            |why: String| StorageError::state(format!("the change {}: {why}", request.key));
        let artifact = crate::gest_artifact_values::artifact_from_values(
            crate::gest_artifact_values::ArtifactValueInputs {
                gest_id: serde_json::json!(request.key),
                project_id: serde_json::json!(request.project),
                title: serde_json::json!(request.title),
                body: serde_json::json!(request.body),
                metadata: serde_json::json!({}),
                archived_at: serde_json::Value::Null,
                created_at: request.stamp.clone(),
                updated_at: request.stamp.clone(),
            },
        )
        .map_err(|why| refuse(why.to_string()))?;
        let creation = crate::gest_ticket::artifact_creation_bytes(
            &artifact,
            request.ticket.as_bytes(),
            request.user.as_bytes(),
            request.date,
            limits.admission.parser.input_bytes,
        )
        .map_err(|why| refuse(why.to_string()))?;
        let name = native_name(&creation, work)?;
        let change_id = EntityId {
            key: request.key.to_owned(),
            repository_id: host.clone(),
            ticket_uuid: request.ticket.to_owned(),
        };
        let declaration = Record::LogicalChange(LogicalChange {
            change_id: change_id.clone(),
            entity_state: EntityState {
                repository_id: host.clone(),
                key: request.key.to_owned(),
                ticket_uuid: request.ticket.to_owned(),
                contributor_ids: vec![name.clone()],
                alias_groups: vec![vec![name]],
                scope: Scope::Combined,
            },
            source_repository: Some(Self::source_value(request.source, &host)),
            planned_base: None,
            supersedes: Vec::new(),
        });
        let payload = encode_checked(&declaration).map_err(refuse)?;
        let hash = payload_hash(&payload);
        // The record store gives the declaration the D card one nanosecond after the
        // creation (ENC-07), and refuses the link unless it names that carrier.
        let date = super::change_store::next_carrier_date(request.date, request.date)?;
        let carrier = carrier_bytes(
            RecordKind::LogicalChange,
            &hash,
            request.ticket,
            date,
            request.user,
        )
        .map_err(carrier_refusal)?;
        let mut records = vec![declaration];
        if let Some((task, task_ticket, relation)) = link {
            let mut artifacts: Vec<String> = ticket_artifacts(self, task_ticket, work)
                .await?
                .into_iter()
                .map(|(_, hash)| hash)
                .collect();
            artifacts.sort();
            records.push(Record::PlannedFor(PlannedForLink {
                change_id,
                relation_id: relation.to_owned(),
                issue: EntityId {
                    key: task.to_owned(),
                    repository_id: host.clone(),
                    ticket_uuid: task_ticket.to_owned(),
                },
                issue_state: EntityState {
                    repository_id: host,
                    key: task.to_owned(),
                    ticket_uuid: task_ticket.to_owned(),
                    alias_groups: artifacts.iter().map(|name| vec![name.clone()]).collect(),
                    contributor_ids: artifacts,
                    scope: Scope::Combined,
                },
                declaration: RecordRef {
                    carrier: carrier_hash(&carrier),
                    payload: hash,
                },
                active: true,
                supersedes: Vec::new(),
            }));
        }
        self.store_private_records(
            principal,
            &PrivateRecordWrite {
                entities: &[creation],
                records: &records,
                date: request.date,
                user: request.user,
                locations: &[],
                defaults: &[],
            },
            limits.admission,
            work,
            parse,
            sql,
        )
        .await
        .map(|_| ())
    }
}

impl LocalOwnerRepository {
    /// Start the change of a task in one transaction.
    ///
    /// The call runs the checks of each command, and checks that the location of the
    /// source is still registered. It reads the live changes of the task for the source.
    ///
    /// With none, it writes the implicit change through the record store. The change is a
    /// private artifact entity of the project of the task, with the title of the task. Its
    /// `logical_change` declaration and its `planned_for` link, with the exact state of
    /// the task, go with it. With one, it writes no record. In both cases it makes the change the
    /// current change of the location, runs the checks of each command again and commits.
    /// With two or more, it writes nothing.
    /// # Arguments
    /// * `request` - The task, the source, the values of a new change, the date and the user.
    /// * `limits` - Finite content, parser and SQL ceilings for the whole call.
    /// # Returns
    /// What the call did.
    /// # Errors
    /// Refuses a task that the repository does not hold and a location that it no longer
    /// registers. Gives the refusals of the checks of each command, of the proof of the
    /// task and of the record store, exhausted ceilings and SQL failures.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{ChangeStart, ChangeStarted, IssueLimits, LocalOwnerRepository,
    ///     StorageError};
    /// async fn start(owner: &mut LocalOwnerRepository, request: ChangeStart<'_>,
    ///     limits: IssueLimits) -> Result<ChangeStarted, StorageError> {
    ///     owner.start_change(request, limits).await
    /// }
    /// ```
    pub async fn start_change(
        &mut self,
        request: ChangeStart<'_>,
        limits: IssueLimits,
    ) -> Result<ChangeStarted, StorageError> {
        let mut budget = Budget::new(limits.admission.content)?;
        let mut parse = ParseWork::new(limits.admission.parser)?;
        let mut sql = SqlWork {
            rows: limits.sql_rows,
            bytes: limits.sql_bytes,
        };
        let mut tx = self.store.begin_write().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget).await?;
            tx.check_recording_state(&self.principal, limits.admission, &mut budget).await?;
            tx.require_recording_empty_tables().await?;
            let location = tx.location_of(&self.principal, request.source, &mut budget).await?;
            let task_ticket = task_ticket(&mut tx, request.task, &mut budget)
                .await?
                .ok_or_else(|| StorageError::state(format!("the repository holds no task {}", request.task)))?;
            let live = tx.live_changes(&self.principal, request.task, request.source, &mut budget).await?;
            let (started, key, ticket) = match live.as_slice() {
                [] => {
                    tx.write_change(&self.principal, &request, &task_ticket, limits, (&mut budget, &mut parse, &mut sql)).await?;
                    (ChangeStarted::Made(request.key.to_owned()), request.key.to_owned(), request.ticket.to_owned())
                }
                [one] => (ChangeStarted::Current(one.key.clone()), one.key.clone(), one.ticket.clone()),
                several => {
                    return Ok(ChangeStarted::Several(several.iter().map(|entry| entry.key.clone()).collect()));
                }
            };
            tx.execute_bound("INSERT OR REPLACE INTO g_current_change(owner_id,location_id,change_key,change_ticket) VALUES(?1,?2,?3,?4)", vec![Value::Text(self.principal.owner.clone()), Value::Text(location), Value::Text(key), Value::Text(ticket)]).await?;
            tx.check_recording_state(&self.principal, limits.admission, &mut budget).await?;
            Ok(started)
        }
        .await;
        let result = tx.record(result);
        tx.commit().await.and(result)
    }

    /// Read the changes that a query selects, with the source and the tasks of each.
    ///
    /// The call runs the checks of each command, reads the declaration of each change and
    /// changes nothing.
    /// # Arguments
    /// * `query` - A prefix of a change key, or a task and a source.
    /// * `limits` - Finite content and parser ceilings for the whole call.
    /// # Returns
    /// Each change, in key order.
    /// # Errors
    /// Refuses a prefix that is not letters from `[k-z]`, a declaration that is not one of
    /// this build, the refusals of the checks of each command, exhausted ceilings and SQL
    /// failures.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{AdmissionLimits, ChangeEntry, ChangeQuery, LocalOwnerRepository,
    ///     StorageError};
    /// async fn show(owner: &mut LocalOwnerRepository, limits: AdmissionLimits)
    ///     -> Result<Vec<ChangeEntry>, StorageError> {
    ///     owner.find_changes(ChangeQuery::Key("kq"), limits).await
    /// }
    /// ```
    pub async fn find_changes(
        &mut self,
        query: ChangeQuery<'_>,
        limits: AdmissionLimits,
    ) -> Result<Vec<ChangeEntry>, StorageError> {
        let mut budget = Budget::new(limits.content)?;
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            tx.check_recording_state(&self.principal, limits, &mut budget)
                .await?;
            match query {
                ChangeQuery::Key(prefix) => {
                    if prefix.is_empty()
                        || prefix.len() > 32
                        || !prefix.bytes().all(|byte| (b'k'..=b'z').contains(&byte))
                    {
                        return Err(StorageError::state(format!(
                            "the change key {prefix:?} is not letters from k to z"
                        )));
                    }
                    let keys = bounded_rows(
                        &mut tx,
                        CHANGES_MATCHING,
                        vec![Value::Text(format!("{prefix}*"))],
                        usize::MAX,
                        256,
                        &mut budget,
                    )
                    .await?;
                    let mut found = Vec::new();
                    for row in &keys {
                        found.push(
                            tx.change_entry(&self.principal, &text(row.first())?, &mut budget)
                                .await?,
                        );
                    }
                    Ok(found)
                }
                ChangeQuery::Task { task, source } => {
                    tx.live_changes(&self.principal, task, source, &mut budget)
                        .await
                }
                ChangeQuery::Current(source) => {
                    let location = tx.location_of(&self.principal, source, &mut budget).await?;
                    let current = bounded_rows(
                        &mut tx,
                        CURRENT_CHANGE,
                        vec![
                            Value::Text(self.principal.owner.clone()),
                            Value::Text(location),
                        ],
                        1,
                        256,
                        &mut budget,
                    )
                    .await?;
                    let mut found = Vec::new();
                    for key in texts(&current)? {
                        found.push(tx.change_entry(&self.principal, &key, &mut budget).await?);
                    }
                    Ok(found)
                }
            }
        }
        .await;
        let result = tx.record(result);
        tx.rollback().await?;
        result
    }
}

#[cfg(test)]
#[path = "../../tests/support/storage_change_start.rs"]
mod tests;
